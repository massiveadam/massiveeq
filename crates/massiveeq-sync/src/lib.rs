//! Optional account sync of MassiveEQ profiles, shared by the Linux daemon
//! and the Android app. Protocol and rules: docs/sync.md.
pub mod engine;
pub mod local;
pub mod protocol;
pub mod remote;
pub mod state;

pub use engine::{Report, SyncError, sync};
pub use local::{Local, LocalProfile, StorageLocal};
pub use protocol::{Account, Content, RemoteProfile};
pub use remote::{Http, Remote, RemoteError};
pub use state::{DEFAULT_SERVER, Known, SyncState};
