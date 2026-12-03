//! Platform-independent on-screen control surface for touch builds.
//!
//! The crate knows nothing about Bevy, Android or the game: it turns a list of control
//! [`Spec`]s into a persisted [`Layout`], resolves touches to widgets ([`resolve`]), tracks which
//! finger holds which widget ([`Tracker`]) and implements layout editing ([`Editor`]).
//! Every platform build reuses it unchanged and only feeds in touches and draws the result.
//!
//! Coordinates: positions are fractions of the window width/height; sizes are fractions of the
//! window HEIGHT, so widgets keep their shape when the aspect ratio changes.

pub mod edit;
pub mod hit;
pub mod layout;
pub mod stick;
pub mod store;
pub mod tracker;

pub use edit::{Editor, HoldZone};
pub use hit::{Px, resolve};
pub use layout::{Layout, Placement, Rect, Role, Spec};
pub use stick::{Basis, Drive, Steer, Stick, drive};
pub use tracker::Tracker;
