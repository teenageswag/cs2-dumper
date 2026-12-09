//! Shared binary reading and parsing primitives (PE64, Steam/CS2 discovery,
//! VPK v2 archives, Valve KeyValues, and SHA-256).

pub mod game_dir;
pub mod keyvalues;
pub mod pe_image;
pub mod sha256;
pub mod vpk;

pub use game_dir::{GameInstall, SteamInf};
pub use keyvalues::{KvValue, parse_keyvalues};
pub use pe_image::{PdbInfo, PeImage, SectionInfo};
pub use sha256::{sha256_bytes, sha256_hex};
pub use vpk::{VpkArchive, VpkEntry};
