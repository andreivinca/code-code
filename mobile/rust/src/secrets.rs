//! What the app keeps secret: this device's SSH key. On a phone the platform's
//! store keeps it (the Keychain, the Android Keystore); elsewhere a file only
//! the user can read.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use code_code_remote_client::ssh::DeviceKey;

/// The name the device's key is kept under.
const DEVICE_KEY: &str = "device-key";

/// A store of secrets by name.
pub trait Secrets: Send + Sync {
    /// The secret kept as `name`, if there is one.
    fn read(&self, name: &str) -> Result<Option<String>>;
    /// Keep `value` as `name`, replacing what was kept.
    fn write(&self, name: &str, value: &str) -> Result<()>;
}

/// Secrets as files of a folder, readable by the user alone.
pub struct FileSecrets {
    dir: PathBuf,
}

impl FileSecrets {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }
}

impl Secrets for FileSecrets {
    fn read(&self, name: &str) -> Result<Option<String>> {
        match std::fs::read_to_string(self.dir.join(name)) {
            Ok(value) => Ok(Some(value)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err).with_context(|| format!("couldn't read the secret {name}")),
        }
    }

    fn write(&self, name: &str, value: &str) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(name);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        use std::io::Write as _;
        options.open(&path)?.write_all(value.as_bytes()).with_context(|| format!("couldn't keep the secret {name}"))
    }
}

/// Secrets in the iPhone's Keychain as items of `service`, on this device
/// only: never synced, never restored onto another phone, readable once the
/// phone was unlocked after a restart (so that a connection can come back in
/// the background).
#[cfg(target_os = "ios")]
pub struct KeychainSecrets {
    service: String,
}

#[cfg(target_os = "ios")]
impl KeychainSecrets {
    pub fn new(service: &str) -> Self {
        Self { service: service.to_owned() }
    }
}

/// The Keychain's answer for an item it doesn't hold (`errSecItemNotFound`).
#[cfg(target_os = "ios")]
const ITEM_NOT_FOUND: i32 = -25300;

#[cfg(target_os = "ios")]
impl Secrets for KeychainSecrets {
    fn read(&self, name: &str) -> Result<Option<String>> {
        match security_framework::passwords::get_generic_password(&self.service, name) {
            Ok(value) => Ok(Some(String::from_utf8(value).context("the Keychain holds a damaged secret")?)),
            Err(err) if err.code() == ITEM_NOT_FOUND => Ok(None),
            Err(err) => Err(anyhow::anyhow!("the Keychain didn't give the secret {name}: {err}")),
        }
    }

    fn write(&self, name: &str, value: &str) -> Result<()> {
        use security_framework::access_control::{ProtectionMode, SecAccessControl};
        use security_framework::passwords::{self, PasswordOptions};
        let mut options = PasswordOptions::new_generic_password(&self.service, name);
        let this_device = SecAccessControl::create_with_protection(Some(ProtectionMode::AccessibleAfterFirstUnlockThisDeviceOnly), 0)?;
        options.set_access_control(this_device);
        passwords::set_generic_password_options(value.as_bytes(), options).with_context(|| format!("the Keychain didn't keep the secret {name}"))
    }
}

/// This device's key, made and kept in `secrets` the first time.
pub fn device_key(secrets: &dyn Secrets) -> Result<DeviceKey> {
    if let Some(kept) = secrets.read(DEVICE_KEY)? {
        return DeviceKey::from_openssh(&kept);
    }
    let key = DeviceKey::generate()?;
    secrets.write(DEVICE_KEY, &key.to_openssh()?)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_keeps_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = FileSecrets::new(dir.path().to_path_buf());
        let first = device_key(&secrets).unwrap();
        let again = device_key(&secrets).unwrap();
        assert_eq!(first.authorized_key("phone").unwrap(), again.authorized_key("phone").unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_reads_a_secret() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        FileSecrets::new(dir.path().to_path_buf()).write("x", "secret").unwrap();
        let mode = std::fs::metadata(dir.path().join("x")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
