//! The app. On an iPhone it keeps its machines in its Application Support
//! folder and its key in the Keychain; on a desktop, to reach real machines
//! with it before a phone, in the folder given:
//! `cargo run -p code-code-mobile --bin code-code-mobile -- <folder>`.

#[cfg(target_os = "ios")]
fn main() -> anyhow::Result<()> {
    use code_code_mobile::app::FromPlatform;
    use code_code_mobile::secrets::KeychainSecrets;
    let home = std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("the app has no home folder"))?;
    let dir = std::path::Path::new(&home).join("Library/Application Support/code-code");
    let application = gpui_platform::application();
    let (sender, links) = futures::channel::mpsc::unbounded();
    application.on_open_urls(move |urls| {
        for url in urls {
            let _ = sender.unbounded_send(url);
        }
    });
    let from_platform = FromPlatform { links: Some(links), ..FromPlatform::default() };
    code_code_mobile::app::run(application, &dir, &KeychainSecrets::new("code-code"), "iPhone", from_platform)
}

#[cfg(target_os = "android")]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("on Android the app starts from its activity, which needs GPUI's Android platform (docs/mobile.md)")
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn main() -> anyhow::Result<()> {
    use code_code_core::plugin::remote::this_computer;
    use code_code_mobile::secrets::FileSecrets;
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let dir = std::env::args_os().nth(1).map(std::path::PathBuf::from).ok_or_else(|| anyhow::anyhow!("usage: code-code-mobile <folder for its machines and key>"))?;
    code_code_mobile::app::run(gpui_kit::application(), &dir, &FileSecrets::new(dir.join("secrets")), &this_computer(), Default::default())
}
