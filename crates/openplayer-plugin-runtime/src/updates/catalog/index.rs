//! A release index is data only. URLs are constructed from the subscribed
//! GitHub repository, package filename and stable tag, never from index URLs.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    schema: u32,
    source: String,
    entries: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    tag: String,
    manifest: String,
    digest: String,
    module: Option<Module>,
    #[serde(default, rename = "serviceModules")]
    service_modules: std::collections::BTreeMap<String, Module>,
    skill: Option<Module>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Module {
    name: String,
    size: usize,
    digest: String,
}

fn digest(value: &str) -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(
        value.strip_prefix("sha256:").context("Missing SHA-256")?,
        &mut bytes,
    )?;
    Ok(bytes)
}

fn service_asset(
    manifest: &PluginManifest,
    stem: &str,
    windows: Option<Module>,
    mut variants: std::collections::BTreeMap<String, Module>,
) -> Result<ReleaseAsset> {
    ensure!(
        windows.is_some() == manifest.supports_platform("windows-x64"),
        "Windows module mismatch"
    );
    if let Some(file) = windows {
        ensure!(
            variants.insert("windows-x64".into(), file).is_none(),
            "Duplicate Windows module"
        );
    }
    ensure!(
        variants.len() == manifest.platforms.len().max(1),
        "Missing service variant"
    );
    let mut selected = None;
    for (platform, file) in variants {
        let ext = if platform == "windows-x64" {
            "exe"
        } else {
            &platform
        };
        ensure!(
            manifest.supports_platform(&platform)
                && file.name == format!("{stem}.{ext}")
                && (1..=crate::module_limit(Some(Runtime::Service))).contains(&file.size),
            "Invalid service module"
        );
        digest(&file.digest)?;
        if platform == current_platform() || selected.is_none() {
            selected = Some(ReleaseAsset {
                file: Asset {
                    name: file.name,
                    state: "uploaded".into(),
                    size: file.size,
                    digest: Some(file.digest),
                },
                checksum: None,
            });
        }
    }
    selected.context("Missing service executable")
}

pub(super) fn parse(source: &str, schema: u32, bytes: &[u8]) -> Result<Vec<Listing>> {
    let index: Index = serde_json::from_slice(bytes)?;
    ensure!(
        matches!(schema, 2..=5)
            && index.schema == schema
            && source.eq_ignore_ascii_case(&index.source)
            && (1..=128).contains(&index.entries.len()),
        "Invalid catalog source or size"
    );
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for entry in index.entries {
        ensure!(
            entry.manifest.len() <= MAX_MANIFEST
                && Sha256::digest(entry.manifest.as_bytes()).as_slice() == digest(&entry.digest)?,
            "Invalid catalog manifest digest"
        );
        let manifest =
            PluginManifest::from_json(entry.manifest.as_bytes()).map_err(anyhow::Error::msg)?;
        let repo = manifest
            .repository
            .as_ref()
            .context("Missing catalog repository")?;
        let version = Version::parse(&manifest.version)?;
        ensure!(
            manifest.api_version == schema.min(3)
                && version.pre.is_empty()
                && entry.tag == format!("v{version}")
                && format!("{}/{}", repo.owner, repo.name).eq_ignore_ascii_case(source)
                && seen.insert(manifest.id.clone()),
            "Invalid catalog package identity"
        );
        let module = if manifest.runtime == Some(Runtime::Service) {
            let stem = repo
                .manifest
                .strip_suffix(PACKAGE_SUFFIX)
                .context("Invalid catalog filename")?;
            ensure!(
                schema >= 4 || entry.service_modules.is_empty(),
                "Unexpected service variants"
            );
            Some(service_asset(
                &manifest,
                stem,
                entry.module,
                entry.service_modules,
            )?)
        } else {
            ensure!(
                entry.service_modules.is_empty(),
                "Unexpected service variants"
            );
            match (manifest.runtime, entry.module) {
                (None, None) => None,
                (Some(runtime), Some(file)) => {
                    let stem = repo
                        .manifest
                        .strip_suffix(PACKAGE_SUFFIX)
                        .context("Invalid catalog filename")?;
                    ensure!(
                        file.name == format!("{stem}.{}", runtime.extension())
                            && (1..=crate::module_limit(Some(runtime))).contains(&file.size),
                        "Invalid catalog module"
                    );
                    digest(&file.digest)?;
                    Some(ReleaseAsset {
                        file: Asset {
                            name: file.name,
                            state: "uploaded".into(),
                            size: file.size,
                            digest: Some(file.digest),
                        },
                        checksum: None,
                    })
                }
                _ => anyhow::bail!("Catalog runtime mismatch"),
            }
        };
        let skill = match (skill_asset_name(&manifest), entry.skill) {
            (None, None) => None,
            (Some(name), Some(file))
                if name == file.name && (1..=MAX_SKILL).contains(&file.size) =>
            {
                digest(&file.digest)?;
                Some(ReleaseAsset {
                    file: Asset {
                        name,
                        state: "uploaded".into(),
                        size: file.size,
                        digest: Some(file.digest),
                    },
                    checksum: None,
                })
            }
            _ => anyhow::bail!("Catalog guide mismatch"),
        };
        if crate::views::check_version(&manifest).is_err() {
            continue;
        }
        items.push(Listing {
            manifest,
            tag: entry.tag,
            module,
            skill,
            embedded: None,
        });
    }
    Ok(items)
}

pub(super) fn fetch(client: &Client, source: &str) -> Result<Option<Vec<Listing>>> {
    fetch_snapshot(source, |schema| {
        let response = client
            .get(format!(
                "https://github.com/{source}/releases/latest/download/catalog-v{schema}.json"
            ))
            .timeout(Duration::from_secs(12))
            .send()?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(small_body(
            response.error_for_status()?,
            RELEASE_LIST_LIMIT,
        )?))
    })
}

fn fetch_snapshot(
    source: &str,
    mut get: impl FnMut(u32) -> Result<Option<Vec<u8>>>,
) -> Result<Option<Vec<Listing>>> {
    for schema in [5, 4, 3, 2] {
        if let Some(bytes) = get(schema)? {
            let entries = parse(source, schema, &bytes)?;
            if !entries.is_empty() || schema == 2 {
                return Ok(Some(entries));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn service_modules_match_declared_platform_and_digest() -> Result<()> {
        let mut manifest = PluginManifest {
            runtime: Some(Runtime::Service),
            ..Default::default()
        };
        let module = |ext: &str| Module {
            name: format!("speech.{ext}"),
            size: 128,
            digest: format!("sha256:{}", "01".repeat(32)),
        };
        let windows = || Some(module("exe"));
        assert!(service_asset(&manifest, "speech", windows(), Default::default()).is_ok());
        manifest.platforms = [
            "windows-x64",
            "linux-x64",
            "linux-arm64",
            "macos-x64",
            "macos-arm64",
        ]
        .map(String::from)
        .into();
        let mut variants = std::collections::BTreeMap::new();
        assert!(service_asset(&manifest, "speech", windows(), Default::default()).is_err());
        for target in &manifest.platforms[1..] {
            variants.insert(target.clone(), module(target));
        }
        let asset = service_asset(&manifest, "speech", windows(), variants)?;
        assert_eq!(
            asset.file.name,
            format!("speech.{}", Runtime::Service.extension())
        );
        manifest.platforms.truncate(2);
        for invalid in [
            module("linux-arm64"),
            Module {
                digest: "invalid".into(),
                ..module("linux-x64")
            },
        ] {
            assert!(
                service_asset(
                    &manifest,
                    "speech",
                    windows(),
                    [("linux-x64".into(), invalid)].into()
                )
                .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn api3_guide_is_digest_bound_and_fallback_requires_an_absent_catalog() -> Result<()> {
        let source = "Example/repo";
        let mut m = PluginManifest::from_json(include_bytes!(
            "../../../../openplayer-plugin-sdk/examples/smart-capture-v3.opplugin.json"
        ))
        .map_err(anyhow::Error::msg)?;
        m.repository = Some(PluginRepository {
            owner: "Example".into(),
            name: "repo".into(),
            manifest: "test.opplugin.json".into(),
        });
        let index = |m: &PluginManifest| -> Result<serde_json::Value> {
            let text = m.to_json().map_err(anyhow::Error::msg)?;
            let digest = format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())));
            Ok(
                json!({"schema":m.api_version,"source":source,"entries":[{"tag":format!("v{}",m.version),"manifest":text,"digest":digest}]}),
            )
        };
        let mut doc = index(&m)?;
        assert!(parse(source, 3, &serde_json::to_vec(&doc)?).is_err());
        doc["entries"][0]["skill"] = json!({"name":"test.SKILL.md","size":10,"digest":format!("sha256:{}", "00".repeat(32))});
        assert_eq!(parse(source, 3, &serde_json::to_vec(&doc)?)?.len(), 1);
        // Catalog v4 carries localized API 3 manifests, not a new guest ABI.
        let v3 = doc.clone();
        let fallback = fetch_snapshot(source, |schema| {
            Ok((schema == 3).then(|| serde_json::to_vec(&v3).unwrap()))
        })?
        .unwrap();
        assert_eq!(fallback[0].manifest.api_version, 3);
        doc["schema"] = json!(4);
        assert_eq!(parse(source, 4, &serde_json::to_vec(&doc)?)?.len(), 1);
        assert!(parse(source, 3, &serde_json::to_vec(&doc)?).is_err());
        doc["schema"] = json!(5);
        assert_eq!(parse(source, 5, &serde_json::to_vec(&doc)?)?.len(), 1);
        doc["entries"][0]["skill"]["name"] = json!("../test.SKILL.md");
        assert!(
            fetch_snapshot(source, |schema| {
                assert_eq!(schema, 5);
                Ok(Some(serde_json::to_vec(&doc)?))
            })
            .is_err()
        );
        m.api_version = 2;
        m.minimum_host_version = None;
        m.ai = None;
        m.tools.clear();
        m.provides.clear();
        let v2 = index(&m)?;
        let items = fetch_snapshot(source, |schema| {
            Ok(if schema == 2 {
                Some(serde_json::to_vec(&v2)?)
            } else {
                None
            })
        })?
        .unwrap();
        assert_eq!(items[0].manifest.api_version, 2);
        Ok(())
    }
    #[test]
    fn only_matching_verified_packages_are_accepted() -> Result<()> {
        let text = include_str!("../../../tests/fixtures/api2/subtitle-typography.opplugin.json");
        let m = PluginManifest::from_json(text.as_bytes()).map_err(anyhow::Error::msg)?;
        let repo = m.repository.unwrap();
        let source = format!("{}/{}", repo.owner, repo.name);
        let hash = format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())));
        let mut doc = json!({"schema":2,"source":source,"entries":[{"tag":format!("v{}",m.version),"manifest":text,"digest":hash,
            "module":{"name":repo.manifest.replace(PACKAGE_SUFFIX,".wasm"),"size":123,"digest":hash}}]});
        let parse_doc = |d: &serde_json::Value| parse(&source, 2, &serde_json::to_vec(d).unwrap());
        assert_eq!(parse_doc(&doc)?.len(), 1);
        assert!(parse("other/repo", 2, &serde_json::to_vec(&doc)?).is_err());
        for (field, value) in [
            ("tag", json!("v9.0.0")),
            ("digest", json!("bad")),
            ("module", serde_json::Value::Null),
        ] {
            let mut bad = doc.clone();
            bad["entries"][0][field] = value;
            assert!(parse_doc(&bad).is_err());
        }
        doc["entries"][0]["module"]["name"] = json!("../other.dll");
        assert!(parse_doc(&doc).is_err());
        Ok(())
    }
}
