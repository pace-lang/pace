use crate::{
    find_manifest, parse_manifest,
    resolve::{
        DependencyResolver, current_sdk_version, is_sdk_compatible, version_req_allows_prerelease,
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

fn format_version_diff(current: &str, target: &str, use_color: bool) -> String {
    if target == "-" {
        return if use_color {
            "\x1b[2m-\x1b[0m".to_string()
        } else {
            "-".to_string()
        };
    }

    if !use_color {
        return target.to_string();
    }

    let (Ok(cur), Ok(tgt)) = (
        semver::Version::parse(current),
        semver::Version::parse(target),
    ) else {
        return target.to_string();
    };

    let mut suffix = String::new();
    if !tgt.pre.is_empty() {
        suffix.push('-');
        suffix.push_str(tgt.pre.as_str());
    }
    if !tgt.build.is_empty() {
        suffix.push('+');
        suffix.push_str(tgt.build.as_str());
    }

    if tgt.major > cur.major {
        format!("\x1b[1;31m{}\x1b[0m", target)
    } else if tgt.minor > cur.minor {
        format!(
            "\x1b[2m{}.\x1b[0m\x1b[1;33m{}.{}{}\x1b[0m",
            tgt.major, tgt.minor, tgt.patch, suffix
        )
    } else if tgt.patch > cur.patch {
        format!(
            "\x1b[2m{}.{}.\x1b[0m\x1b[1;32m{}{}\x1b[0m",
            tgt.major, tgt.minor, tgt.patch, suffix
        )
    } else if !tgt.pre.is_empty() {
        format!(
            "\x1b[2m{}.{}.{}-\x1b[0m\x1b[1;36m{}\x1b[0m",
            tgt.major,
            tgt.minor,
            tgt.patch,
            &suffix[1..]
        )
    } else {
        format!("\x1b[1;32m{}\x1b[0m", target)
    }
}

struct TableCell {
    plain_len: usize,
    styled: String,
}

impl TableCell {
    fn new(plain: &str, styled: String) -> Self {
        Self {
            plain_len: plain.chars().count(),
            styled,
        }
    }
}

fn render_outdated_table(entries: &[OutdatedEntry], use_color: bool) -> String {
    let headers = ["Package", "Current", "Update", "Latest"];
    let mut widths: [usize; 4] = headers.map(|h| h.len());

    let mut rows: Vec<[TableCell; 4]> = Vec::with_capacity(entries.len());
    for entry in entries {
        let (pkg_plain, pkg_styled) = if entry.kind == "direct" {
            (entry.name.clone(), entry.name.clone())
        } else {
            let plain = format!("{} ({})", entry.name, entry.kind);
            let styled = if use_color {
                format!("{} \x1b[2m({})\x1b[0m", entry.name, entry.kind)
            } else {
                plain.clone()
            };
            (plain, styled)
        };

        let cur_cell = TableCell::new(&entry.current, entry.current.clone());
        let upd_cell = TableCell::new(
            &entry.compatible,
            format_version_diff(&entry.current, &entry.compatible, use_color),
        );
        let lat_cell = TableCell::new(
            &entry.latest,
            format_version_diff(&entry.current, &entry.latest, use_color),
        );
        let pkg_cell = TableCell::new(&pkg_plain, pkg_styled);

        let row = [pkg_cell, cur_cell, upd_cell, lat_cell];
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.plain_len);
        }
        rows.push(row);
    }

    let border = |left: &str, mid: &str, right: &str| -> String {
        let segs: Vec<String> = widths.iter().map(|&w| "─".repeat(w + 2)).collect();
        let line = format!("{}{}{}", left, segs.join(mid), right);
        if use_color {
            format!("\x1b[2m{}\x1b[0m", line)
        } else {
            line
        }
    };

    let vbar = if use_color {
        "\x1b[2m│\x1b[0m"
    } else {
        "│"
    };

    let format_row = |cells: &[TableCell; 4]| -> String {
        let mut line = String::from(vbar);
        for (i, cell) in cells.iter().enumerate() {
            let pad = widths[i].saturating_sub(cell.plain_len);
            line.push(' ');
            line.push_str(&cell.styled);
            for _ in 0..pad {
                line.push(' ');
            }
            line.push(' ');
            line.push_str(vbar);
        }
        line
    };

    let header_cells: [TableCell; 4] = headers.map(|h| {
        let styled = if use_color {
            format!("\x1b[1;94m{}\x1b[0m", h)
        } else {
            h.to_string()
        };
        TableCell::new(h, styled)
    });

    let mut out = Vec::with_capacity(rows.len() * 2 + 4);
    out.push(border("┌", "┬", "┐"));
    out.push(format_row(&header_cells));
    let mid_border = border("├", "┼", "┤");
    for row in &rows {
        out.push(mid_border.clone());
        out.push(format_row(row));
    }
    out.push(border("└", "┴", "┘"));
    out.join("\n")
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
        let use_color = std::io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none();
        println!("{}", render_outdated_table(&entries, use_color));
    }

    if exit_code && !entries.is_empty() {
        return Err(format!("{} outdated package(s) found", entries.len()));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_version_diff_colors_by_semver_bump() {
        assert_eq!(format_version_diff("1.0.0", "-", false), "-");
        assert_eq!(format_version_diff("1.0.0", "-", true), "\x1b[2m-\x1b[0m");
        assert_eq!(format_version_diff("1.0.0", "2.0.0", false), "2.0.0");
        assert_eq!(
            format_version_diff("1.0.0", "2.0.0", true),
            "\x1b[1;31m2.0.0\x1b[0m"
        );
        assert_eq!(
            format_version_diff("0.1.1", "0.2.0", true),
            "\x1b[2m0.\x1b[0m\x1b[1;33m2.0\x1b[0m"
        );
        assert_eq!(
            format_version_diff("1.167.44", "1.167.45", true),
            "\x1b[2m1.167.\x1b[0m\x1b[1;32m45\x1b[0m"
        );
    }

    #[test]
    fn render_outdated_table_plain_has_no_bump_column_and_aligns() {
        let entries = vec![
            OutdatedEntry {
                name: "hello_pace".to_string(),
                kind: "direct".to_string(),
                current: "0.1.1".to_string(),
                compatible: "-".to_string(),
                latest: "0.2.0".to_string(),
                bump: "minor".to_string(),
            },
            OutdatedEntry {
                name: "test_helper".to_string(),
                kind: "dev".to_string(),
                current: "1.2.3".to_string(),
                compatible: "1.2.4".to_string(),
                latest: "2.0.0".to_string(),
                bump: "major".to_string(),
            },
        ];

        let table = render_outdated_table(&entries, false);
        let expected = "\
┌───────────────────┬─────────┬────────┬────────┐
│ Package           │ Current │ Update │ Latest │
├───────────────────┼─────────┼────────┼────────┤
│ hello_pace        │ 0.1.1   │ -      │ 0.2.0  │
├───────────────────┼─────────┼────────┼────────┤
│ test_helper (dev) │ 1.2.3   │ 1.2.4  │ 2.0.0  │
└───────────────────┴─────────┴────────┴────────┘";
        assert_eq!(table, expected);
    }

    #[test]
    fn render_outdated_table_colored_preserves_alignment() {
        let entries = vec![OutdatedEntry {
            name: "hello_pace".to_string(),
            kind: "direct".to_string(),
            current: "0.1.1".to_string(),
            compatible: "-".to_string(),
            latest: "0.2.0".to_string(),
            bump: "minor".to_string(),
        }];

        let table = render_outdated_table(&entries, true);
        // Strip ANSI escape sequences and verify structure matches plain output
        let stripped: String = {
            let mut res = String::new();
            let mut chars = table.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    while let Some(&next) = chars.peek() {
                        chars.next();
                        if next == 'm' {
                            break;
                        }
                    }
                } else {
                    res.push(c);
                }
            }
            res
        };
        assert_eq!(stripped, render_outdated_table(&entries, false));
    }
}
