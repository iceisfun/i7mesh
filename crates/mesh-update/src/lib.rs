//! Finds, checks and installs new releases.
//!
//! Everything slow happens on a thread of the [`Updater`]; the interface only polls it. Nothing here
//! runs by itself: without an `Updater` the program never uses the network, and only the window makes one.
//!
//! A release is the assets `i7mesh-<version>-<platform>.<ext>` and `SHA256SUMS` on GitHub. That file is
//! asked for under `latest`, so one small request tells the version, the name and the checksum, without
//! the GitHub API and its limits. The checksum guards against damage. It comes from the same place as
//! the package, so who is trusted is GitHub and the certificate of its server.

mod archive;
mod install;
mod release;
mod updater;

pub use install::{ask_version, clean_up};
pub use release::{Platform, Release, Source, Version};
pub use updater::{Setup, State, Updater};

/// Where the project lives.
pub const REPOSITORY: &str = "https://github.com/iceisfun/i7mesh";

/// Why there is no update. The text is for the person.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("The update server could not be reached: {0}")]
    Offline(String),
    #[error("The update server has had too many requests from this network. Try again later")]
    Busy,
    #[error("The update server answered with status {0}")]
    Status(u16),
    #[error("Nothing has been released yet")]
    NoRelease,
    #[error("There is no download for this platform")]
    NoPackage,
    #[error("The list of the release is not as expected: {0}")]
    BadList(String),
    #[error("The download is damaged: its checksum is wrong")]
    Checksum,
    #[error("The package is not as expected: {0}")]
    BadPackage(String),
    #[error("The new program does not run here: {0}")]
    DoesNotRun(String),
    #[error("You may not write to {0}")]
    NotWritable(String),
    #[error("Another i7mesh is installing an update right now")]
    Taken,
    #[error("This is a development build. It does not replace itself")]
    Development,
    #[error("Cancelled")]
    Cancelled,
    #[error("The files could not be replaced: {0}")]
    Io(String),
}
