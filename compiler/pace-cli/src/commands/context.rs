use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::get_project_info;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextBin {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectContext {
    pub sdk: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub entry_points: Vec<String>,
    pub bins: Vec<ContextBin>,
    pub src: Vec<String>,
    pub tests: Vec<String>,
    pub dependencies: BTreeMap<String, String>,
    pub dev_dependencies: BTreeMap<String, String>,
    pub doc_commands: Vec<String>,
}

fn collect_pace_files_rel(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_pace_files_rel(root, &path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("pace")
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn format_dep_spec(dep: &pace_pkg::Dependency) -> String {
    if let Some(v) = dep.version() {
        v.to_string()
    } else if let Some(p) = dep.path() {
        format!("path:{}", p)
    } else {
        "*".to_string()
    }
}

pub(crate) fn gather_project_context(root: &Path) -> Result<ProjectContext, String> {
    let manifest_path = root.join("pace.toml");
    let toml = pace_pkg::parse_manifest(&manifest_path)?;

    let has_lib = root.join("src/lib.pace").is_file();
    let has_main = root.join("src/main.pace").is_file();
    let resolved_bins = toml.resolved_bins(root);
    let bins: Vec<ContextBin> = resolved_bins
        .iter()
        .map(|b| ContextBin {
            name: b.name.clone(),
            path: b
                .path
                .strip_prefix(root)
                .unwrap_or(&b.path)
                .to_string_lossy()
                .replace('\\', "/"),
        })
        .collect();

    let kind = if has_lib && !bins.is_empty() {
        "lib+bin"
    } else if has_lib {
        "lib"
    } else {
        "app"
    }
    .to_string();

    let mut entry_points = Vec::new();
    if has_lib {
        entry_points.push("src/lib.pace".to_string());
    }
    if has_main && !entry_points.iter().any(|e| e == "src/main.pace") {
        entry_points.push("src/main.pace".to_string());
    }
    for bin in &bins {
        if !entry_points.contains(&bin.path) {
            entry_points.push(bin.path.clone());
        }
    }

    let mut src = Vec::new();
    collect_pace_files_rel(root, &root.join("src"), &mut src);
    src.sort();

    let mut tests = Vec::new();
    collect_pace_files_rel(root, &root.join("test"), &mut tests);
    tests.sort();

    let locked = pace_pkg::resolve::DependencyResolver::read_lockfile(&root.join("pace.lock")).ok();
    let mut dependencies = BTreeMap::new();
    for (name, dep) in &toml.dependencies {
        let ver = locked
            .as_ref()
            .and_then(|l| l.packages.get(name))
            .map(|p| p.version.clone())
            .unwrap_or_else(|| format_dep_spec(dep));
        dependencies.insert(name.clone(), ver);
    }
    let mut dev_dependencies = BTreeMap::new();
    for (name, dep) in &toml.dev_dependencies {
        let ver = locked
            .as_ref()
            .and_then(|l| l.packages.get(name))
            .map(|p| p.version.clone())
            .unwrap_or_else(|| format_dep_spec(dep));
        dev_dependencies.insert(name.clone(), ver);
    }

    let mut doc_commands = vec!["pace doc --lang".to_string(), "pace doc std".to_string()];
    for name in dependencies.keys() {
        doc_commands.push(format!("pace doc {}", name));
    }
    for name in dev_dependencies.keys() {
        doc_commands.push(format!("pace doc {}", name));
    }

    Ok(ProjectContext {
        sdk: env!("CARGO_PKG_VERSION").to_string(),
        name: toml.package.name,
        version: toml.package.version,
        kind,
        entry_points,
        bins,
        src,
        tests,
        dependencies,
        dev_dependencies,
        doc_commands,
    })
}

pub(crate) fn render_context_text(ctx: &ProjectContext) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "project: {}@{} ({})\n",
        ctx.name, ctx.version, ctx.kind
    ));
    out.push_str(&format!("sdk: {}\n", ctx.sdk));
    if !ctx.entry_points.is_empty() {
        out.push_str(&format!("entry: {}\n", ctx.entry_points.join(", ")));
    }
    if !ctx.src.is_empty() {
        out.push_str(&format!("src: {}\n", ctx.src.join(", ")));
    }
    if !ctx.tests.is_empty() {
        out.push_str(&format!("test: {}\n", ctx.tests.join(", ")));
    }
    if !ctx.dependencies.is_empty() {
        let deps: Vec<String> = ctx
            .dependencies
            .iter()
            .map(|(k, v)| format!("{}@{}", k, v))
            .collect();
        out.push_str(&format!("deps: {}\n", deps.join(", ")));
    }
    if !ctx.dev_dependencies.is_empty() {
        let deps: Vec<String> = ctx
            .dev_dependencies
            .iter()
            .map(|(k, v)| format!("{}@{}", k, v))
            .collect();
        out.push_str(&format!("dev-deps: {}\n", deps.join(", ")));
    }
    out.push_str(&format!("docs: {}\n", ctx.doc_commands.join(" | ")));
    out
}

pub(crate) fn render_context_json(ctx: &ProjectContext) -> Result<String, String> {
    let mut map = serde_json::Map::new();
    map.insert("sdk".to_string(), serde_json::json!(ctx.sdk));
    map.insert("name".to_string(), serde_json::json!(ctx.name));
    map.insert("version".to_string(), serde_json::json!(ctx.version));
    map.insert("kind".to_string(), serde_json::json!(ctx.kind));
    map.insert(
        "entry_points".to_string(),
        serde_json::json!(ctx.entry_points),
    );
    if !ctx.bins.is_empty() {
        let bins: Vec<serde_json::Value> = ctx
            .bins
            .iter()
            .map(|b| serde_json::json!({ "name": b.name, "path": b.path }))
            .collect();
        map.insert("bins".to_string(), serde_json::Value::Array(bins));
    }
    map.insert("src".to_string(), serde_json::json!(ctx.src));
    map.insert("tests".to_string(), serde_json::json!(ctx.tests));
    if !ctx.dependencies.is_empty() {
        map.insert(
            "dependencies".to_string(),
            serde_json::json!(ctx.dependencies),
        );
    }
    if !ctx.dev_dependencies.is_empty() {
        map.insert(
            "dev_dependencies".to_string(),
            serde_json::json!(ctx.dev_dependencies),
        );
    }
    map.insert(
        "doc_commands".to_string(),
        serde_json::json!(ctx.doc_commands),
    );
    serde_json::to_string(&serde_json::Value::Object(map))
        .map_err(|e| format!("Failed to serialize context JSON: {}", e))
}

pub(crate) fn execute_context(json: bool) -> Result<(), String> {
    let (root, _) = get_project_info()?;
    let ctx = gather_project_context(&root)?;
    if json {
        println!("{}", render_context_json(&ctx)?);
    } else {
        print!("{}", render_context_text(&ctx));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_compact_text_and_single_line_json() {
        let ctx = ProjectContext {
            sdk: "0.5.0-dev".to_string(),
            name: "my_api".to_string(),
            version: "0.1.0".to_string(),
            kind: "app".to_string(),
            entry_points: vec!["src/main.pace".to_string()],
            bins: vec![ContextBin {
                name: "my_api".to_string(),
                path: "src/main.pace".to_string(),
            }],
            src: vec!["src/main.pace".to_string(), "src/routes.pace".to_string()],
            tests: vec!["test/main.pace".to_string()],
            dependencies: BTreeMap::from([("stride".to_string(), "0.4.2".to_string())]),
            dev_dependencies: BTreeMap::new(),
            doc_commands: vec![
                "pace doc --lang".to_string(),
                "pace doc std".to_string(),
                "pace doc stride".to_string(),
            ],
        };

        let text = render_context_text(&ctx);
        assert!(text.contains("project: my_api@0.1.0 (app)\n"));
        assert!(text.contains("sdk: 0.5.0-dev\n"));
        assert!(text.contains("entry: src/main.pace\n"));
        assert!(text.contains("src: src/main.pace, src/routes.pace\n"));
        assert!(text.contains("test: test/main.pace\n"));
        assert!(text.contains("deps: stride@0.4.2\n"));
        assert!(text.contains("docs: pace doc --lang | pace doc std | pace doc stride\n"));

        let json = render_context_json(&ctx).unwrap();
        assert!(!json.contains('\n'));
        assert!(json.contains("\"name\":\"my_api\""));
        assert!(json.contains("\"stride\":\"0.4.2\""));
    }

    #[test]
    fn gather_context_prefers_lockfile_versions() {
        let dir = std::env::temp_dir().join(format!("pace_context_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir_all(dir.join("test")).unwrap();
        fs::write(
            dir.join("pace.toml"),
            "[package]\nname = \"ctx_demo\"\nversion = \"0.2.0\"\n\n[environment]\nsdk = \">=0.4.0\"\n\n[dependencies]\nstride = \"^0.4.0\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("pace.lock"),
            "version = 1\n\n[packages.stride]\nversion = \"0.4.2\"\n",
        )
        .unwrap();
        fs::write(dir.join("src/main.pace"), "fn main() {}\n").unwrap();
        fs::write(dir.join("test/main.pace"), "fn main() {}\n").unwrap();

        let ctx = gather_project_context(&dir).unwrap();
        assert_eq!(ctx.name, "ctx_demo");
        assert_eq!(ctx.kind, "app");
        assert_eq!(
            ctx.dependencies.get("stride").map(String::as_str),
            Some("0.4.2")
        );
        assert!(ctx.doc_commands.contains(&"pace doc stride".to_string()));
        let _ = fs::remove_dir_all(&dir);
    }
}
