//! Local multiplayer identities. The per-user database is shared by installed game versions.
use arena_net_io::native::{Contact, HostInvite};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    io,
    path::{Path, PathBuf},
};

pub(super) struct Store(PathBuf);

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

impl Store {
    pub fn user() -> Result<Self> {
        let home = |key| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        #[cfg(target_os = "windows")]
        let base = home("LOCALAPPDATA");
        #[cfg(target_os = "macos")]
        let base = home("HOME").map(|p| p.join("Library/Application Support"));
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let base = home("XDG_DATA_HOME").or_else(|| home("HOME").map(|p| p.join(".local/share")));
        Self::open(
            &base
                .ok_or("Cannot locate user data directory")?
                .join("BobotArena2"),
        )
    }

    fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("multiplayer.sqlite3");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path)?;
        let db = Connection::open(&path)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS identity (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1), secret BLOB NOT NULL, code TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS contacts (endpoint TEXT PRIMARY KEY, code TEXT NOT NULL);")?;
        Ok(Self(path))
    }

    pub fn invite(&self) -> Result<HostInvite> {
        let mut db = Connection::open(&self.0)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let saved = tx
            .query_row(
                "SELECT secret, code FROM identity WHERE singleton=1",
                [],
                |row| Ok((row.get::<_, [u8; 32]>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        let invite = match saved {
            Some((secret, code)) => HostInvite::from_secret(code.parse()?, &secret),
            None => {
                let invite = HostInvite::generate();
                tx.execute(
                    "INSERT INTO identity VALUES (1, ?1, ?2)",
                    params![invite.secret_bytes(), invite.code.to_string()],
                )?;
                invite
            }
        };
        tx.commit()?;
        Ok(invite)
    }

    pub fn update_invite(&self, invite: &HostInvite) -> Result<()> {
        Connection::open(&self.0)?.execute(
            "UPDATE identity SET code=?1 WHERE singleton=1 AND secret=?2",
            params![invite.code.to_string(), invite.secret_bytes()],
        )?;
        Ok(())
    }

    pub fn remember(&self, contact: Contact) -> Result<()> {
        Connection::open(&self.0)?.execute(
            "INSERT INTO contacts VALUES (?1, ?2) ON CONFLICT(endpoint) DO UPDATE SET code=excluded.code",
            params![contact.id.to_string(), contact.code.to_string()])?;
        Ok(())
    }

    pub fn contacts(&self) -> Result<Vec<Contact>> {
        let db = Connection::open(&self.0)?;
        let mut query = db.prepare("SELECT endpoint, code FROM contacts")?;
        let mut rows = query.query([])?;
        let mut contacts = Vec::new();
        while let Some(row) = rows.next()? {
            let id = row.get::<_, String>(0)?.parse().map_err(io::Error::other)?;
            let code = row.get::<_, String>(1)?.parse()?;
            contacts.push(Contact { id, code });
        }
        Ok(contacts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reopened_store_preserves_host_identity_and_keeps_latest_invitation_per_contact() {
        let path = std::env::temp_dir().join(format!("ra2-lobbies-{}", arena_net_io::ip::nonce()));
        let store = Store::open(&path).unwrap();
        let mut invite = store.invite().unwrap();
        let first = invite.code;
        let id = invite.endpoint_id();
        store.remember(Contact { id, code: first }).unwrap();
        invite.regenerate_code();
        store.update_invite(&invite).unwrap();
        store
            .remember(Contact {
                id,
                code: invite.code,
            })
            .unwrap();
        let reopened = Store::open(&path).unwrap();
        let restored = reopened.invite().unwrap();
        assert_eq!(restored.endpoint_id(), id);
        assert_eq!(restored.code, invite.code);
        assert_ne!(restored.code, first);
        assert_eq!(
            reopened.contacts().unwrap(),
            vec![Contact {
                id,
                code: invite.code
            }]
        );
        std::fs::remove_file(reopened.0).unwrap();
        std::fs::remove_dir(path).unwrap();
    }
}
