//! Reusable input masks, applied equally to typing, clipboard and undo/redo.
#[derive(Clone, Copy)]
pub(crate) struct GroupedCode {
    pub digits: usize,
    pub group: usize,
    pub hex_paste: usize,
}
impl GroupedCode {
    pub fn format(
        &self,
        before: &str,
        after: &str,
        head: usize,
        anchor: usize,
        old_head: usize,
    ) -> (String, usize, usize) {
        let collapsed = head == anchor;
        let hex = after.trim();
        let invitation = hex.contains('@');
        let full_hex = hex.len() == self.hex_paste && hex.bytes().all(|c| c.is_ascii_hexdigit());
        let editing_hex =
            before.len() > self.digits + 1 && before.bytes().all(|c| c.is_ascii_hexdigit());
        if invitation || full_hex || editing_hex {
            // A copied invite contains the formatted room code followed by @ and the endpoint ID.
            let keep = |c: &char| c.is_ascii_hexdigit() || invitation && matches!(c, '@' | '-');
            let limit = if invitation {
                self.hex_paste + 1 + self.digits + self.digits.saturating_sub(1) / self.group
            } else {
                self.hex_paste
            };
            let value: String = hex
                .chars()
                .filter(keep)
                .take(limit)
                .map(|c| c.to_ascii_lowercase())
                .collect();
            let position = |p: usize| {
                after[..after.floor_char_boundary(p.min(after.len()))]
                    .chars()
                    .filter(keep)
                    .count()
                    .min(value.len())
            };
            return (value.clone(), position(head), position(anchor));
        }
        let mut digits: String = after
            .chars()
            .filter(char::is_ascii_digit)
            .take(self.digits)
            .collect();
        let mut count = after[..after.floor_char_boundary(head.min(after.len()))]
            .chars()
            .filter(char::is_ascii_digit)
            .count()
            .min(digits.len());
        let old_digits = before.chars().filter(char::is_ascii_digit).count();
        // Backspace/Delete over the generated separator deletes the adjacent
        // digit, rather than immediately re-inserting an undeletable dash.
        if after.len() < before.len()
            && old_digits == digits.len()
            && before.contains('-')
            && !after.contains('-')
            && head == self.group
        {
            let index = if old_head > head {
                count = count.saturating_sub(1);
                count
            } else {
                count
            };
            if index < digits.len() {
                digits.remove(index);
            }
        }
        let mut value = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && i % self.group == 0 {
                value.push('-');
            }
            value.push(c);
        }
        let position = |n: usize| n + n.saturating_sub(1) / self.group;
        let head = position(count.min(digits.len()));
        let anchor = if collapsed {
            head
        } else {
            position(
                after[..after.floor_char_boundary(anchor.min(after.len()))]
                    .chars()
                    .filter(char::is_ascii_digit)
                    .count()
                    .min(digits.len()),
            )
        };
        (value, head, anchor)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const CODE: GroupedCode = GroupedCode {
        digits: 8,
        group: 4,
        hex_paste: 64,
    };
    #[test]
    fn masks_typing_and_paste_preserves_zeroes_and_rejects_junk() {
        assert_eq!(CODE.format("", "00 27 3106", 10, 10, 0).0, "0027-3106");
        assert_eq!(CODE.format("", "dsadasdasd", 10, 10, 0).0, "");
        let invite = format!("0027-3106@{}", "ab".repeat(32));
        assert_eq!(
            CODE.format("", &invite, invite.len(), invite.len(), 0).0,
            invite
        );
        let (value, head, _) = CODE.format("1234", "12345", 5, 5, 4);
        assert_eq!((value.as_str(), head), ("1234-5", 6));
        assert_eq!(CODE.format("", "1234567890", 10, 10, 0).0, "1234-5678");
        assert_eq!(
            CODE.format("", &"AB".repeat(32), 64, 64, 0).0,
            "ab".repeat(32)
        );
    }
    #[test]
    fn separator_can_be_deleted_in_both_directions() {
        assert_eq!(CODE.format("1234-5678", "12345678", 4, 4, 5).0, "1235-678");
        assert_eq!(CODE.format("1234-5678", "12345678", 4, 4, 4).0, "1234-678");
    }
}
