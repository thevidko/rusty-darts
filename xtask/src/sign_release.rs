//! `cargo xtask sign-release <tag>`: signs a draft release's update files
//! with the maintainer's minisign key, on the maintainer's machine.
//!
//! 1. reads the draft with `gh release view` and downloads the Linux
//!    archive and the Windows installer with `gh release download`,
//! 2. signs each with `minisign` (or `rsign`), which asks for the key's
//!    password; the trusted comment is the one `darts-update` requires,
//!    `rusty-darts <version> <platform> <file name>`,
//! 3. verifies each signature exactly as the app will, with the public key
//!    built into the app (`darts_update::PUBLIC_KEY`),
//! 4. uploads the `.minisig` files and prints the command that publishes.
//!
//! The secret key never leaves this machine. See RELEASING.md.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};
use darts_update::{Platform, Version, release, signature};

#[derive(Debug, clap::Args)]
pub struct SignReleaseArgs {
    /// The release tag, e.g. v0.2.0.
    pub tag: String,
    /// The minisign secret key (default: minisign's own default,
    /// ~/.minisign/minisign.key).
    #[arg(long)]
    pub secret_key: Option<PathBuf>,
    /// Signing tool: `minisign` or `rsign` (rsign2).
    #[arg(long, default_value = "minisign")]
    pub tool: String,
    /// Work folder for the downloaded files and signatures.
    #[arg(long, default_value = "target/sign-release")]
    pub dir: PathBuf,
    /// Sign and verify, but do not upload.
    #[arg(long)]
    pub no_upload: bool,
    /// Also sign a release that is already published.
    #[arg(long)]
    pub allow_published: bool,
}

pub fn run(args: &SignReleaseArgs) -> anyhow::Result<()> {
    let tag = args.tag.trim();
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .with_context(|| format!("{tag} is not v<semver>"))?;
    let key = signature::parse_public_key(darts_update::PUBLIC_KEY).context(
        "darts_update::PUBLIC_KEY is still the placeholder (or invalid). Put your minisign \
         public key there first (RELEASING.md), release that build, then sign.",
    )?;

    // 1. The draft and its files.
    let view = gh(&["release", "view", tag, "--json", "isDraft,assets,url"])?;
    let view: serde_json::Value =
        serde_json::from_str(&view).context("unexpected `gh release view` output")?;
    if view["isDraft"] != serde_json::Value::Bool(true) && !args.allow_published {
        bail!("{tag} is already published; pass --allow-published to sign it anyway");
    }
    let present: Vec<&str> = view["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str())
        .collect();
    let files: Vec<(Platform, String)> = [Platform::LinuxX64, Platform::WindowsX64]
        .into_iter()
        .map(|p| (p, release::asset_name(&version, p)))
        .collect();
    for (_, name) in &files {
        if !present.contains(&name.as_str()) {
            bail!("{tag} has no asset {name} (assets: {present:?})");
        }
    }
    let dir = args.dir.join(tag);
    std::fs::create_dir_all(&dir)?;
    for (_, name) in &files {
        let _ = std::fs::remove_file(dir.join(name));
        println!("Downloading {name}");
        gh(&[
            "release",
            "download",
            tag,
            "--pattern",
            name,
            "--dir",
            path_str(&dir)?,
        ])?;
    }

    // 2. and 3. Sign and check each.
    let mut signatures = Vec::new();
    for (platform, name) in &files {
        let file = dir.join(name);
        let sig = dir.join(release::signature_name(name));
        let comment = signature::trusted_comment(&version, *platform, name);
        let _ = std::fs::remove_file(&sig);
        println!("Signing {name}\n  trusted comment: {comment}");
        sign(args, &file, &sig, &comment)?;
        let text = std::fs::read_to_string(&sig)
            .with_context(|| format!("{} was not written", sig.display()))?;
        let expected = signature::Expected {
            version: &version,
            platform: *platform,
            file_name: name,
        };
        signature::verify_file(&key, &file, &text, &expected).with_context(|| {
            format!(
                "the new signature of {name} does not verify with the app's public key; \
                 did you sign with the matching secret key?"
            )
        })?;
        println!("  ✓ verifies with the app's public key");
        signatures.push(sig);
    }

    // 4. Upload.
    if args.no_upload {
        println!(
            "Not uploading (--no-upload). Signatures are in {}",
            dir.display()
        );
        return Ok(());
    }
    let mut upload = vec!["release", "upload", tag, "--clobber"];
    for s in &signatures {
        upload.push(path_str(s)?);
    }
    gh(&upload)?;
    println!("✓ Uploaded the signatures to {tag}.");
    println!(
        "\nCheck the draft ({}), then publish it:\n\n  gh release edit {tag} --draft=false\n",
        view["url"].as_str().unwrap_or("gh release view --web")
    );
    Ok(())
}

fn sign(args: &SignReleaseArgs, file: &Path, sig: &Path, comment: &str) -> anyhow::Result<()> {
    let mut cmd = Command::new(&args.tool);
    match args.tool.as_str() {
        "minisign" => {
            cmd.arg("-S");
            if let Some(k) = &args.secret_key {
                cmd.arg("-s").arg(k);
            }
            cmd.arg("-m")
                .arg(file)
                .arg("-x")
                .arg(sig)
                .arg("-t")
                .arg(comment);
        }
        "rsign" => {
            cmd.arg("sign");
            if let Some(k) = &args.secret_key {
                cmd.arg("-s").arg(k);
            }
            cmd.arg("-x").arg(sig).arg("-t").arg(comment).arg(file);
        }
        other => bail!("unknown --tool {other}; use minisign or rsign"),
    }
    // Inherits the terminal, so the tool asks for the password itself.
    let status = cmd.status().with_context(|| {
        format!(
            "could not run {}; install it (Arch: pacman -S minisign; or cargo install rsign2)",
            args.tool
        )
    })?;
    if !status.success() {
        bail!("{} failed for {}", args.tool, file.display());
    }
    Ok(())
}

fn gh(args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("gh")
        .args(args)
        .output()
        .context("could not run gh (GitHub CLI); install it and run `gh auth login`")?;
    if !out.status.success() {
        bail!(
            "gh {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn path_str(p: &Path) -> anyhow::Result<&str> {
    p.to_str()
        .with_context(|| format!("{} is not valid UTF-8", p.display()))
}
