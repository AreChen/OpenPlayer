use super::*;

pub fn sdk_dependency() -> Result<String> {
    let local = env::var_os("OPENPLAYER_SDK_PATH").map(PathBuf::from);
    if let Some(dir) = local {
        ensure!(
            dir.join("Cargo.toml").is_file(),
            "Invalid OPENPLAYER_SDK_PATH"
        );
        return Ok(format!(
            "path = {}",
            serde_json::to_string(&dir.canonicalize()?)?
        ));
    }
    // The CLI binary can be moved away from its build machine.
    Ok(format!(
        "git = \"https://github.com/AreChen/OpenPlayer.git\", tag = \"v{}\"",
        env!("CARGO_PKG_VERSION")
    ))
}

pub fn doctor() -> Result<()> {
    for tool in ["cargo", "rustc", "rustup"] {
        let result = Command::new(tool)
            .arg("--version")
            .output()
            .with_context(|| format!("Install {tool}"))?;
        ensure!(result.status.success(), "{tool} unavailable");
        println!("{}", String::from_utf8_lossy(&result.stdout).trim());
    }
    let targets = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()?;
    println!("SDK {}", sdk_dependency()?);
    ensure!(
        String::from_utf8_lossy(&targets.stdout)
            .lines()
            .any(|s| s == "wasm32-unknown-unknown"),
        "Install guest support with rustup target add wasm32-unknown-unknown"
    );
    Ok(())
}
pub fn verify(path: &Path) -> Result<()> {
    let pkg = LocalPackage::read(path)?;
    pkg.review()?;
    let m = pkg.manifest();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "id":m.id,"version":m.version,"permissions":m.permissions,"ai":m.ai,
            "repository":m.repository,"platforms":m.platforms,"runtime":m.runtime,
            "sha256":hex::encode(Sha256::digest(fs::read(path)?))
        }))?
    );
    Ok(())
}
/// Prepare a review request based on packaged files. Never builds or publishes.
pub fn submit(path: &Path, license: &str, commit: &str, listed: &str) -> Result<()> {
    ensure!(
        commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
        "Pin a full Git commit"
    );
    ensure!(
        !license.is_empty() && license.len() < 80,
        "Provide an SPDX license"
    );
    ensure!(
        listed.len() == 10
            && listed
                .bytes()
                .enumerate()
                .all(|(i, b)| if matches!(i, 4 | 7) {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }),
        "Use YYYY-MM-DD"
    );
    let package = LocalPackage::read(path)?;
    package.review()?;
    let m = package.manifest();
    ensure!(
        m.api_version == 3 && m.description.is_some(),
        "Provide API 3 and a description"
    );
    let repo = m
        .repository
        .as_ref()
        .context("Set manifest.repository to the release source")?;
    let dir = path.parent().context("Missing release directory")?;
    let manifest = dir.join(&repo.manifest);
    let text = fs::read_to_string(&manifest)?;
    let supplied = PluginManifest::from_json(text.as_bytes()).map_err(anyhow::Error::msg)?;
    ensure!(
        serde_json::to_value(m)? == serde_json::to_value(supplied)?,
        "Archive manifest mismatch"
    );
    let scratch = tempfile::tempdir()?;
    let other = scratch.path().join("review.opplugin");
    LocalPackage::pack(&manifest, &other)?;
    ensure!(
        package.review()? == LocalPackage::read(&other)?.review()?,
        "Release files differ from the archive"
    );
    let stem = repo
        .manifest
        .strip_suffix(".opplugin.json")
        .context("Bad release manifest")?;
    let file = |name: String| -> Result<Value> {
        let bytes = fs::read(dir.join(&name))?;
        Ok(
            json!({"name":name,"size":bytes.len(),"digest":format!("sha256:{}",hex::encode(Sha256::digest(&bytes)))}),
        )
    };
    let mut entry = json!({"tag":format!("v{}",m.version),"manifest":text,"digest":format!("sha256:{}",hex::encode(Sha256::digest(text.as_bytes())))});
    if let Some(runtime) = m.runtime {
        entry["module"] = file(format!("{stem}.{}", runtime.extension()))?;
    }
    if let Some(guide) = LocalPackage::read_guide(dir, m)? {
        let name = format!("{stem}.SKILL.md");
        ensure!(
            fs::read(dir.join(&name))? == guide.as_bytes(),
            "Release Skill mismatch"
        );
        entry["skill"] = file(name)?;
    }
    let kind = if let Some(theme) = package.theme()? {
        serde_json::to_value(theme.theme.kind)?
    } else {
        json!("plugin")
    };
    let doc = json!({"source":format!("{}/{}",repo.owner,repo.name),"kind":kind,"license":license,
        "commit":commit.to_ascii_lowercase(),"listed":listed,"entry":entry,"previews":[]});
    let dest = dir.join(format!("{}.json", m.id));
    let output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)?;
    serde_json::to_writer_pretty(output, &doc)?;
    println!("{}", dest.display());
    Ok(())
}
