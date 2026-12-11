//! Optional account sync of MassiveEQ profiles, shared by the Linux daemon
//! and the Android and Mac apps. Protocol and rules: docs/sync.md.
pub mod client_api;
pub mod engine;
pub mod local;
pub mod protocol;
pub mod remote;
pub mod state;

pub use engine::{Report, SyncError, sync};
pub use local::{Deleted, Local, LocalProfile, StorageLocal};
pub use protocol::{Account, Content, RemoteProfile};
pub use remote::{Http, Remote, RemoteError};
pub use state::{DEFAULT_SERVER, Known, SyncState};

pub const SERVER_URL_ERROR: &str = "the server address must use https:// (http:// is allowed only for localhost, 127.0.0.1, or ::1)";

pub fn validate_server_url(server: &str) -> Result<(), &'static str> {
    let uri: ureq::http::Uri = server.parse().map_err(|_| SERVER_URL_ERROR)?;
    let authority = uri.authority().ok_or(SERVER_URL_ERROR)?;
    if authority.as_str().contains('@') || uri.host().is_none() {
        return Err(SERVER_URL_ERROR);
    }
    match uri.scheme_str() {
        Some("https") => Ok(()),
        Some("http")
            if matches!(
                uri.host(),
                Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
            ) =>
        {
            Ok(())
        }
        _ => Err(SERVER_URL_ERROR),
    }
}

#[cfg(test)]
mod server_tests {
    use super::*;
    #[test]
    fn requires_https_except_loopback() {
        for server in [
            "https://sync.example.com",
            "http://localhost:8787",
            "http://127.0.0.1",
            "http://[::1]:8787",
        ] {
            assert_eq!(validate_server_url(server), Ok(()), "{server}");
        }
        for server in [
            "http://example.com",
            "ftp://localhost",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "http://127.0.0.2",
            "http://[::2]",
            "https://",
            "https:///example.com",
            "http://localhost\\@example.com",
        ] {
            assert_eq!(
                validate_server_url(server),
                Err(SERVER_URL_ERROR),
                "{server}"
            );
        }
    }
}
