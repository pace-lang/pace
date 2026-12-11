use crate::{
    find_manifest, parse_manifest,
    resolve::{
        DependencyResolver, current_sdk_version, is_sdk_compatible,
        version_req_allows_prerelease,
    },
    semver_req::VersionConstraint,
};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::env;
use tokio::task::JoinSet;

#[derive(Debug, Serialize)]
struct OutdatedEntry {
    name: String,
    kind: String,
    current: String,
    compatible: String,
    latest: String,
    bump: String,
}

pub async fn list_outdated() -> Result<(), String> {
    list_outdated_full(false, false, false).await
}

pub async fn list_outdated_with_options(json: bool, exit_code: bool) -> Result<(), String> {
    list_outdated_full(json, exit_code, false).await
}

fn classify_semver_bump(current: &semver::Version, latest: &semver::Version) -> &'static str {
    if latest.major > current.major {
        "major"
    } else if latest.minor > current.minor {
        "minor"
    } else if latest.patch > current.patch {
        "patch"
    } else {
        "prerelease"
    }
}

pub async fn list_outdated_full(
    json: bool,
    exit_code: bool,
    direct_only: bool,
) -> Result<(), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;

    let root = manifest_path.parent().ok_or("Invalid manifest path")?;
    let toml = parse_manifest(&manifest_path)?;
    let lockfile_path = root.join("pace.lock");

    // If lockfile is absent, fall back to resolving against registry so un-locked projects work too
    let lock = if lockfile_path.exists() {
        DependencyResolver::read_lockfile(&lockfile_path)?
    } else {
        let mut r = DependencyResolver::new();
        r.resolve_from_dir(&toml, root, true).await?
    };

    let mut constraints_map: HashMap<String, Vec<String>> = HashMap::new();
    for (pkg_name, dep) in toml.dependencies.iter().chain(toml.dev_dependencies.iter()) {
        if dep.path().is_none() {
            constraints_map
                .entry(pkg_name.clone())
                .or_default()
                .push(dep.version().unwrap_or("*").to_string());
        }
    }

    let mut queries = BTreeMap::new();
    for (pkg_name, locked_pkg) in &lock.packages {
        if locked_pkg
            .source
            .as_deref()
            .is_some_and(|s| s.starts_with("local+"))
        {
            continue;
        }
        queries.insert(pkg_name.clone(), locked_pkg.version.clone());
    }

    let mut join_set = JoinSet::new();
    for pkg_name in queries.keys() {
        let name = pkg_name.clone();
        join_set.spawn(async move {
            let mut r = DependencyResolver::new();
            let info_res = r.get_package_info(&name).await;
            (name, info_res)
        });
    }

    let mut fetched = BTreeMap::new();
    let mut fetch_errors = Vec::new();
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok((name, Ok(info))) => {
                fetched.insert(name, info);
            }
            Ok((name, Err(err))) => fetch_errors.push(format!("{}: {}", name, err)),
            Err(e) => fetch_errors.push(e.to_string()),
        }
    }

    // Collect transitive dependency constraints from the currently locked versions' metadata
    for (pkg_name, locked_ver_str) in &queries {
        if let Some(info) = fetched.get(pkg_name)
            && let Some(ver_info) = info
                .version_info
                .iter()
                .find(|v| v.version == *locked_ver_str)
        {
            for (sub_name, sub_req) in &ver_info.dependencies {
                constraints_map
                    .entry(sub_name.clone())
                    .or_default()
                    .push(sub_req.clone());
            }
        }
    }

    let sdk_version = current_sdk_version();
    let mut entries = Vec::new();

    for (pkg_name, locked_ver_str) in &queries {
        let Some(info) = fetched.get(pkg_name) else {
            continue;
        };
        let Ok(locked_ver) = semver::Version::parse(locked_ver_str) else {
            continue;
        };

        let parsed_reqs: Vec<VersionConstraint> = constraints_map
            .get(pkg_name)
            .map(|list| {
                list.iter()
                    .filter_map(|s| VersionConstraint::parse(s).ok())
                    .collect()
            })
            .unwrap_or_default();

        let allow_pre = !locked_ver.pre.is_empty()
            || parsed_reqs
                .iter()
                .any(|r| version_req_allows_prerelease(Some(r)));

        let mut highest_ver: Option<semver::Version> = None;
        let mut highest_compatible_ver: Option<semver::Version> = None;

        for v_info in &info.version_info {
            if v_info.yanked {
                continue;
            }
            let Ok(ver) = semver::Version::parse(&v_info.version) else {
                continue;
            };
            if !ver.pre.is_empty() && !allow_pre {
                continue;
            }
            if highest_ver.as_ref().is_none_or(|hv| ver > *hv) {
                highest_ver = Some(ver.clone());
            }
            let matches_all = if parsed_reqs.is_empty() {
                true
            } else {
                parsed_reqs.iter().all(|req| req.matches(&ver))
            };
            if matches_all
                && is_sdk_compatible(v_info.sdk.as_deref(), &sdk_version)
                && highest_compatible_ver.as_ref().is_none_or(|hv| ver > *hv)
            {
                highest_compatible_ver = Some(ver);
            }
        }

        if let Some(latest_ver) = highest_ver
            && latest_ver > locked_ver
        {
            let kind = if toml.dependencies.contains_key(pkg_name) {
                "direct"
            } else if toml.dev_dependencies.contains_key(pkg_name) {
                "dev"
            } else {
                "transitive"
            };
            if direct_only && kind == "transitive" {
                continue;
            }
            let compatible = match highest_compatible_ver {
                Some(ref cv) if *cv > locked_ver => cv.to_string(),
                _ => "-".to_string(),
            };
            let bump = classify_semver_bump(&locked_ver, &latest_ver).to_string();
            entries.push(OutdatedEntry {
                name: pkg_name.clone(),
                kind: kind.to_string(),
                current: locked_ver_str.clone(),
                compatible,
                latest: latest_ver.to_string(),
                bump,
            });
        }
    }

    if !fetch_errors.is_empty() {
        return Err(format!(
            "Failed to check some packages:\n{}",
            fetch_errors.join("\n")
        ));
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&entries).unwrap_or_else(|_| "[]".to_string())
        );
    } else if entries.is_empty() {
        println!("Everything is up to date.");
    } else {
        use std::io::IsTerminal;
        let use_color = std::io::stdout().is_terminal();
        println!(
            "{:<20} {:<12} {:<13} {:<13} {:<13} {:<10}",
            "Package", "Kind", "Current", "Update", "Latest", "Bump"
        );
        println!(
            "{:-<20} {:-<12} {:-<13} {:-<13} {:-<13} {:-<10}",
            "", "", "", "", "", ""
        );
        for entry in &entries {
            let bump_display = if use_color {
                match entry.bump.as_str() {
                    "major" => format!("\x1b[31m{}\x1b[0m", entry.bump),
                    "minor" => format!("\x1b[33m{}\x1b[0m", entry.bump),
                    "patch" => format!("\x1b[32m{}\x1b[0m", entry.bump),
                    _ => entry.bump.clone(),
                }
            } else {
                entry.bump.clone()
            };
            println!(
                "{:<20} {:<12} {:<13} {:<13} {:<13} {:<10}",
                entry.name, entry.kind, entry.current, entry.compatible, entry.latest, bump_display
            );
        }
    }

    if exit_code && !entries.is_empty() {
        return Err(format!("{} outdated package(s) found", entries.len()));
    }

    Ok(())
}

