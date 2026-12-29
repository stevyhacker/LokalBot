#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeArtifact {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub archive_kind: ArchiveKind,
    pub binary_path_in_archive: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeManifest {
    pub bun: RuntimeArtifact,
    pub bun_binary_sha256: Option<String>,
    pub pi_cli_sha256: Option<String>,
    pub package_json_sha256: Option<String>,
    pub lockfile_sha256: Option<String>,
    pub pi_runtime_tree_sha256: Option<String>,
    pub approximate_download_bytes: u64,
    pub approximate_installed_bytes: u64,
}

pub const BUN_VERSION: &str = "1.4.5";
pub const PI_VERSION: &str = "1.10.0";

pub const PACKAGE_JSON_SHA256: &str =
    "f621c7273b3dc4ee9f6dce66407923bae591095d94c5b60614a60ad370cb018a";
pub const LOCKFILE_SHA256: &str =
    "b6da28fce33c662d61ba499de23098eaa15e16a1390965297da98063a041adb4";
pub const PI_CLI_SHA256: &str = "e79626f2dd6f94aa45d30f3fa63cd84319a6eefcd150b353cfaf274366926774";

#[cfg(windows)]
mod platform {
    pub const ASSET: &str = "bun-windows-x64";
    pub const ARCHIVE_SHA256: &str =
        "815ab45ec7f549abf87e6869584b506eab088e24225683957b7e150b47d6de30";
    pub const ARCHIVE_SIZE: u64 = 54_437_990;
    pub const BINARY: &str = "bun-windows-x64/bun.exe";
    pub const BINARY_SHA256: &str =
        "e06ad0864463c68892ae71a2a64af7eae1585cac5dd9b80bc042f45605587cb1";
    pub const PI_TREE_SHA256: &str =
        "4f14cfe9bb45e4f455f4ffa903c4968a63b40d9b8e335512802ae65fd893c290";
    pub const DOWNLOAD_BYTES: u64 = 80_000_000;
    pub const INSTALLED_BYTES: u64 = 242_000_000;
}

#[cfg(not(windows))]
mod platform {
    pub const ASSET: &str = "bun-linux-x64";
    pub const ARCHIVE_SHA256: &str =
        "94559b3b528995a49452f9f2404cec74f2efd7d06e0a000a8cd214b02c3666eb";
    pub const ARCHIVE_SIZE: u64 = 51_336_055;
    pub const BINARY: &str = "bun-linux-x64/bun";
    pub const BINARY_SHA256: &str =
        "f05d28a3862f4b84395c7fa32480b835dd47482e80b7e7a49a115227f0c06083";
    pub const PI_TREE_SHA256: &str =
        "176f95cfd165a52d609ec5f9fb3c24d9c0f17c91ff5d1a06d7f3c567ef839859";
    pub const DOWNLOAD_BYTES: u64 = 77_000_000;
    pub const INSTALLED_BYTES: u64 = 234_000_000;
}

impl RuntimeManifest {
    pub fn current() -> Self {
        Self {
            bun: RuntimeArtifact {
                name: format!("Bun {BUN_VERSION}"),
                url: format!(
                    "https://github.com/oven-sh/bun/releases/download/bun-v{BUN_VERSION}/{}.zip",
                    platform::ASSET
                ),
                sha256: platform::ARCHIVE_SHA256.into(),
                size: platform::ARCHIVE_SIZE,
                archive_kind: ArchiveKind::Zip,
                binary_path_in_archive: platform::BINARY.into(),
            },
            bun_binary_sha256: Some(platform::BINARY_SHA256.into()),
            pi_cli_sha256: Some(PI_CLI_SHA256.into()),
            package_json_sha256: Some(PACKAGE_JSON_SHA256.into()),
            lockfile_sha256: Some(LOCKFILE_SHA256.into()),
            pi_runtime_tree_sha256: Some(platform::PI_TREE_SHA256.into()),
            approximate_download_bytes: platform::DOWNLOAD_BYTES,
            approximate_installed_bytes: platform::INSTALLED_BYTES,
        }
    }

    pub fn download_label(&self) -> String {
        megabytes(self.approximate_download_bytes)
    }

    pub fn installed_label(&self) -> String {
        megabytes(self.approximate_installed_bytes)
    }
}

fn megabytes(bytes: u64) -> String {
    let mb = (bytes as f64 / 1_000_000.0 / 5.0).round() * 5.0;
    format!("{mb:.0} MB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_pins_expected_versions() {
        let manifest = RuntimeManifest::current();
        assert_eq!(BUN_VERSION, "1.4.5");
        assert_eq!(PI_VERSION, "1.10.0");
        assert!(manifest.bun.url.contains("bun-v1.4.5/bun-"));
        assert!(manifest.bun.url.ends_with("-x64.zip"));
        for digest in [
            Some(manifest.bun.sha256.clone()),
            manifest.bun_binary_sha256.clone(),
            manifest.pi_cli_sha256.clone(),
            manifest.package_json_sha256.clone(),
            manifest.lockfile_sha256.clone(),
            manifest.pi_runtime_tree_sha256.clone(),
        ] {
            assert!(crate::digest::is_hex_digest(&digest.unwrap()));
        }
    }

    #[test]
    fn bundled_package_files_match_their_pins() {
        use sha2::{Digest as _, Sha256};
        assert_eq!(
            hex::encode(Sha256::digest(crate::resources::PACKAGE_JSON.as_bytes())),
            PACKAGE_JSON_SHA256
        );
        assert_eq!(
            hex::encode(Sha256::digest(crate::resources::BUN_LOCK.as_bytes())),
            LOCKFILE_SHA256
        );
    }

    #[test]
    fn size_labels_round_to_five_megabytes() {
        assert_eq!(megabytes(66_000_000), "65 MB");
        assert_eq!(megabytes(204_000_000), "205 MB");
    }
}
