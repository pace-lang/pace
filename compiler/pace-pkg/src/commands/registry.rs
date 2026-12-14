use super::auth::resolve_auth_token;
use super::registry_base_url;
use crate::validate_package_name;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
struct SearchPackageItem {
    name: String,
    description: Option<String>,
    latest_version: Option<String>,
    downloads: Option<u64>,
    stars: Option<u64>,
    license: Option<String>,
    is_verified: Option<bool>,
    uses_ffi: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize)]
struct SearchApiResponse {
    packages: Vec<SearchPackageItem>,
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b' ' => out.push('+'),
            b => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub async fn search_packages(query: &str, limit: usize, json: bool) -> Result<(), String> {
    let clamped_limit = limit.clamp(1, 100);
    let url = format!(
        "{}/api/packages?q={}&limit={}",
        registry_base_url(),
        percent_encode_query(query.trim()),
        clamped_limit
    );
    let client = crate::resolve::build_http_client();
    let res = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Failed to search registry: {}", e))?;

    if !res.status().is_success() {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        return Err(format!("Registry search failed ({}): {}", status, text));
    }

    let body: SearchApiResponse = res
        .json()
        .await
        .map_err(|e| format!("Invalid search response from registry: {}", e))?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&body.packages).unwrap_or_else(|_| "[]".to_string())
        );
        return Ok(());
    }

    if body.packages.is_empty() {
        println!("No packages found matching '{}'.", query);
        return Ok(());
    }

    for pkg in &body.packages {
        let ver = pkg.latest_version.as_deref().unwrap_or("0.0.0");
        let verified = if pkg.is_verified.unwrap_or(false) {
            " [verified]"
        } else {
            ""
        };
        let ffi = if pkg.uses_ffi.unwrap_or(false) {
            " [ffi]"
        } else {
            ""
        };
        let license = pkg.license.as_deref().unwrap_or("—");
        let downloads = pkg.downloads.unwrap_or(0);
        let stars = pkg.stars.unwrap_or(0);
        println!(
            "{}@{}  {}{}  ({} | {} downloads | {} stars)",
            pkg.name, ver, verified, ffi, license, downloads, stars
        );
        if let Some(desc) = pkg
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            println!("  {}", desc);
        }
    }

    Ok(())
}

pub async fn package_info(target: &str, json: bool) -> Result<(), String> {
    let base_url = registry_base_url();
    let client = crate::resolve::build_http_client();

    let (pkg_name, version_opt) = if let Some((name, ver)) = target.split_once('@') {
        if name.is_empty() || ver.is_empty() {
            return Err(format!("Invalid package specifier '{}'", target));
        }
        validate_package_name(name)?;
        semver::Version::parse(ver).map_err(|e| format!("Invalid version '{}': {}", ver, e))?;
        (name, Some(ver))
    } else {
        validate_package_name(target)?;
        (target, None)
    };

    let url = if let Some(ver) = version_opt {
        format!("{}/api/packages/{}/{}", base_url, pkg_name, ver)
    } else {
        format!("{}/api/packages/{}", base_url, pkg_name)
    };

    let res = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Failed to fetch package info: {}", e))?;

    if !res.status().is_success() {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(err) = val.get("error").and_then(|v| v.as_str())
        {
            return Err(format!("Package lookup failed ({}): {}", status, err));
        }
        return Err(format!("Package lookup failed ({}): {}", status, text));
    }

    let val: serde_json::Value = res
        .json()
        .await
        .map_err(|e| format!("Invalid response from registry: {}", e))?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string())
        );
        return Ok(());
    }

    if let Some(ver) = version_opt {
        println!("{}@{}", pkg_name, ver);
        if let Some(sdk) = val.get("sdk").and_then(|v| v.as_str()) {
            println!("Pace SDK: {}", sdk);
        }
        if let Some(size) = val.get("tarball_size").and_then(|v| v.as_u64()) {
            println!("Size:     {:.1} KB", size as f64 / 1024.0);
        }
        if let Some(sha) = val.get("tarball_sha256").and_then(|v| v.as_str()) {
            println!("SHA-256:  {}", sha);
        }
        if val
            .get("is_yanked")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            println!("Status:   YANKED");
        }
        if let Some(deps) = val.get("dependencies").and_then(|v| v.as_object())
            && !deps.is_empty()
        {
            println!("Dependencies:");
            for (k, v) in deps {
                println!("  {} = {}", k, v.as_str().unwrap_or("*"));
            }
        }
    } else {
        let latest = val
            .get("latest_version")
            .and_then(|v| v.as_str())
            .unwrap_or("none");
        println!("{} (latest: {})", pkg_name, latest);
        if val
            .get("uses_ffi")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            println!("FFI:      yes");
        }
        if let Some(versions) = val.get("versions").and_then(|v| v.as_array()) {
            let list: Vec<&str> = versions
                .iter()
                .filter_map(|v| v.as_str())
                .take(10)
                .collect();
            if !list.is_empty() {
                println!("Versions: {}", list.join(", "));
            }
        }
        if let Some(v_info) = val.get("version_info").and_then(|v| v.as_array())
            && let Some(latest_obj) = v_info
                .iter()
                .find(|item| item.get("version").and_then(|v| v.as_str()) == Some(latest))
        {
            if let Some(sdk) = latest_obj.get("sdk").and_then(|v| v.as_str()) {
                println!("Pace SDK: {}", sdk);
            }
            if let Some(deps) = latest_obj.get("dependencies").and_then(|v| v.as_object())
                && !deps.is_empty()
            {
                println!("Dependencies:");
                for (k, v) in deps {
                    println!("  {} = {}", k, v.as_str().unwrap_or("*"));
                }
            }
        }
        println!("Page:     {}/packages/{}", base_url, pkg_name);
    }

    Ok(())
}

pub async fn yank_package(target: &str, undo: bool) -> Result<(), String> {
    let Some((pkg_name, version)) = target.split_once('@') else {
        return Err("Specify package and version as <name>@<version>".to_string());
    };
    validate_package_name(pkg_name)?;
    semver::Version::parse(version).map_err(|e| format!("Invalid version '{}': {}", version, e))?;

    let token = resolve_auth_token()?;
    let action = if undo { "unyank" } else { "yank" };
    let url = format!(
        "{}/api/packages/{}/{}/{}",
        registry_base_url(),
        pkg_name,
        version,
        action
    );

    let client = crate::resolve::build_http_client();
    let res = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", token))
        .send()
        .await
        .map_err(|e| format!("Failed to send {} request: {}", action, e))?;

    if res.status().is_success() {
        if undo {
            println!("Unyanked {} v{}", pkg_name, version);
        } else {
            println!("Yanked {} v{}", pkg_name, version);
        }
        Ok(())
    } else {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(err) = val.get("error").and_then(|v| v.as_str())
        {
            return Err(format!("Failed to {} ({}): {}", action, status, err));
        }
        Err(format!("Failed to {} ({}): {}", action, status, text))
    }
}
