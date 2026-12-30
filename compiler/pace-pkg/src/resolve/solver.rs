use super::*;

pub(crate) struct SolveCtx<'a> {
    expected_sources: &'a HashMap<String, DepSource>,
    local_packages: &'a LocalResolvedMap,
    sdk_version: &'a Version,
    project_sdk: &'a str,
    prefer_locked: bool,
    unlocked_pkgs: Option<&'a HashSet<String>>,
}

impl Default for DependencyResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl DependencyResolver {
    pub fn new() -> Self {
        let registry_url = env::var("PACE_REGISTRY_URL")
            .unwrap_or_else(|_| "https://pkg.pacelang.dev/api/packages".to_string());
        let static_index_url = env::var("PACE_INDEX_URL")
            .ok()
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| {
                if registry_url.trim_end_matches('/') == "https://pkg.pacelang.dev/api/packages" {
                    Some("https://cdn.pkg.pacelang.dev".to_string())
                } else {
                    None
                }
            });
        Self {
            client: build_http_client(),
            registry_url,
            static_index_url,
            locked_hints: BTreeMap::new(),
            info_cache: HashMap::new(),
            offline: false,
        }
    }

    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    pub fn load_lock(&mut self, lock: PaceLock) {
        self.locked_hints = lock.packages;
    }

    pub fn read_cached_package_info(&self, name: &str) -> Result<RegistryResponse, String> {
        let cache_dir = pace_home_dir()?.join("cache");
        Self::read_cached_package_info_from_dir(&cache_dir, name)
    }

    pub fn read_cached_package_info_from_dir(
        cache_dir: &Path,
        name: &str,
    ) -> Result<RegistryResponse, String> {
        let mut v_info = Vec::new();
        let prefix = format!("{}-", name);
        if let Ok(entries) = fs::read_dir(cache_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().to_string();
                if fname.contains(".tmp") {
                    continue;
                }
                if let Some(ver_str) = fname.strip_prefix(&prefix)
                    && let Some(info) = read_cached_version_from_dir(cache_dir, name, ver_str, None)
                {
                    v_info.push(info);
                }
            }
        }

        if v_info.is_empty() {
            return Err(format!("Failed to find package '{}' in local cache", name));
        }

        v_info.sort_by(|a, b| {
            let va = Version::parse(&a.version).ok();
            let vb = Version::parse(&b.version).ok();
            vb.cmp(&va)
        });

        Ok(RegistryResponse {
            latest_version: v_info.first().map(|v| v.version.clone()),
            version_info: v_info,
        })
    }

    pub async fn get_package_info(&mut self, name: &str) -> Result<RegistryResponse, String> {
        validate_package_name(name)?;
        if let Some(cached) = self.info_cache.get(name) {
            return Ok(cached.clone());
        }

        if self.offline {
            let cached = self.read_cached_package_info(name).map_err(|_| {
                format!(
                    "Offline mode: package '{}' metadata is not available in local cache",
                    name
                )
            })?;
            self.info_cache.insert(name.to_string(), cached.clone());
            return Ok(cached);
        }

        if let Some(index_base) = &self.static_index_url {
            let index_url = format!("{}/{}", index_base, static_index_key(name));
            if let Ok(resp) = self.client.get(&index_url).send().await
                && resp.status().is_success()
                && let Ok(info) = resp.json::<RegistryResponse>().await
            {
                self.info_cache.insert(name.to_string(), info.clone());
                return Ok(info);
            }
        }

        let url = format!("{}/{}", self.registry_url, name);
        match self.client.get(&url).send().await {
            Ok(resp) => {
                if resp.status().is_success() {
                    let info = resp.json::<RegistryResponse>().await.map_err(|e| {
                        format!("Invalid registry metadata for package '{}': {}", name, e)
                    })?;
                    self.info_cache.insert(name.to_string(), info.clone());
                    return Ok(info);
                }
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    return Err(format!("Package '{}' not found in registry", name));
                }
                Err(format!(
                    "Registry returned HTTP {} for package '{}'",
                    resp.status(),
                    name
                ))
            }
            Err(net_err) => self.read_cached_package_info(name).map_err(|_| {
                format!(
                    "Failed to fetch package '{}' from registry ({}) and not present in local cache",
                    name, net_err
                )
            }),
        }
    }

    /// Resolves dependencies reusing locked versions when compatible.
    pub async fn resolve(&mut self, toml: &PaceToml) -> Result<PaceLock, String> {
        self.resolve_with_options(toml, None, true).await
    }

    pub async fn resolve_from_dir(
        &mut self,
        toml: &PaceToml,
        root_dir: &Path,
        prefer_locked: bool,
    ) -> Result<PaceLock, String> {
        self.resolve_with_options(toml, Some(root_dir), prefer_locked)
            .await
    }

    /// Resolves dependencies while keeping packages other than `target_pkg` pinned to the loaded lockfile.
    pub async fn resolve_for_update(
        &mut self,
        toml: &PaceToml,
        root_dir: &Path,
        target_pkg: Option<&str>,
    ) -> Result<PaceLock, String> {
        match target_pkg {
            Some(target) => {
                let mut unlocked = HashSet::new();
                unlocked.insert(target.to_string());
                self.resolve_inner(toml, Some(root_dir), true, Some(&unlocked))
                    .await
            }
            None => self.resolve_inner(toml, Some(root_dir), false, None).await,
        }
    }

    pub async fn resolve_with_options(
        &mut self,
        toml: &PaceToml,
        root_dir: Option<&Path>,
        prefer_locked: bool,
    ) -> Result<PaceLock, String> {
        self.resolve_inner(toml, root_dir, prefer_locked, None)
            .await
    }

    async fn resolve_inner(
        &mut self,
        toml: &PaceToml,
        root_dir: Option<&Path>,
        prefer_locked: bool,
        unlocked_pkgs: Option<&HashSet<String>>,
    ) -> Result<PaceLock, String> {
        let sdk_version = current_sdk_version();

        let mut expected_sources: HashMap<String, DepSource> = HashMap::new();
        let mut constraints: HashMap<String, Vec<VersionConstraint>> = HashMap::new();
        let mut local_packages: LocalResolvedMap = BTreeMap::new();
        type LocalQueueItem = (String, Option<String>, Option<String>, Option<PathBuf>);
        let mut local_queue: Vec<LocalQueueItem> = Vec::new();
        let mut prod_roots = Vec::new();

        let mut root_deps: BTreeMap<String, crate::Dependency> = BTreeMap::new();
        for (name, dep) in &toml.dependencies {
            prod_roots.push(name.clone());
            root_deps.insert(name.clone(), dep.clone());
        }
        for (name, dep) in &toml.dev_dependencies {
            root_deps.entry(name.clone()).or_insert_with(|| dep.clone());
        }

        for (name, dep) in root_deps {
            if name == toml.package.name {
                return Err(format!(
                    "Package '{}' cannot depend on itself",
                    toml.package.name
                ));
            }
            local_queue.push((
                name,
                dep.version().map(|s| s.to_string()),
                dep.path().map(|s| s.to_string()),
                root_dir.map(|p| p.to_path_buf()),
            ));
        }

        let mut idx = 0;
        while idx < local_queue.len() {
            let (name, version_req_str, path_opt, base_dir) = local_queue[idx].clone();
            idx += 1;

            let req = version_req_str
                .as_deref()
                .map(|s| {
                    VersionConstraint::parse(s).map_err(|e| {
                        format!("Invalid version constraint '{}' for {}: {}", s, name, e)
                    })
                })
                .transpose()?;

            let desired_source = match &path_opt {
                Some(p) => {
                    let joined = match &base_dir {
                        Some(dir) => dir.join(p),
                        None => PathBuf::from(p),
                    };
                    let canon = joined.canonicalize().unwrap_or(joined);
                    DepSource::Local(canon)
                }
                None => DepSource::Registry,
            };

            if let Some(prev_src) = expected_sources.get(&name) {
                if *prev_src != desired_source {
                    return Err(format!(
                        "Conflicting sources for dependency '{}': {:?} vs {:?}",
                        name, prev_src, desired_source
                    ));
                }
            } else {
                expected_sources.insert(name.clone(), desired_source.clone());
            }

            if let Some(r) = req {
                add_constraint(&mut constraints, &name, r);
            }

            let Some(raw_path) = path_opt else {
                continue;
            };

            if let Some((existing, _)) = local_packages.get(&name) {
                if let Ok(ver) = Version::parse(&existing.version)
                    && let Some(reqs) = constraints.get(&name)
                    && !reqs.iter().all(|r| r.matches(&ver))
                {
                    return Err(format!(
                        "Local dependency '{}' v{} does not satisfy required constraint [{}]",
                        name,
                        existing.version,
                        format_reqs(reqs)
                    ));
                }
                continue;
            }

            let local_root = match base_dir {
                Some(dir) => dir.join(&raw_path),
                None => PathBuf::from(&raw_path),
            };
            let local_canon = local_root
                .canonicalize()
                .unwrap_or_else(|_| local_root.clone());
            let manifest_path = local_root.join("pace.toml");
            if !local_root.exists() || !manifest_path.exists() {
                return Err(format!(
                    "Local path dependency '{}' not found at {}",
                    name,
                    local_root.display()
                ));
            }

            let local_toml = parse_manifest(&manifest_path)?;
            if local_toml.package.name != name {
                return Err(format!(
                    "Local dependency '{}' points to package '{}' at {} (package name must match dependency key)",
                    name,
                    local_toml.package.name,
                    local_root.display()
                ));
            }
            let local_ver = Version::parse(&local_toml.package.version).map_err(|e| {
                format!(
                    "Local dependency '{}' has invalid version '{}': {}",
                    name, local_toml.package.version, e
                )
            })?;

            if let Some(reqs) = constraints.get(&name)
                && !reqs.iter().all(|r| r.matches(&local_ver))
            {
                return Err(format!(
                    "Local dependency '{}' v{} does not satisfy constraint [{}]",
                    name,
                    local_toml.package.version,
                    format_reqs(reqs)
                ));
            }

            if !is_sdk_compatible(Some(&local_toml.environment.sdk), &sdk_version) {
                return Err(format!(
                    "Local dependency '{}' v{} requires Pace SDK {}, but current SDK is {}",
                    name, local_toml.package.version, local_toml.environment.sdk, sdk_version
                ));
            }
            ensure_dep_sdk_compatible(
                &name,
                &local_toml.package.version,
                Some(&local_toml.environment.sdk),
                &toml.environment.sdk,
            )?;

            let mut sub_names: Vec<String> = local_toml.dependencies.keys().cloned().collect();
            sub_names.sort();
            for dname in &sub_names {
                if dname == &toml.package.name {
                    return Err(format!(
                        "Circular local dependency detected: {} -> {} -> {}",
                        toml.package.name, name, dname
                    ));
                }
                if dname == &name {
                    return Err(format!(
                        "Local dependency '{}' cannot depend on itself",
                        name
                    ));
                }
            }
            local_packages.insert(
                name.clone(),
                (
                    LockedPackage {
                        version: local_toml.package.version.clone(),
                        source: Some(format_local_source(root_dir, &local_canon, &raw_path)),
                        checksum: compute_local_package_checksum(&local_canon),
                        dependencies: sub_names.clone(),
                        dev: false,
                    },
                    sub_names,
                ),
            );

            let ordered_sub: BTreeMap<_, _> = local_toml.dependencies.into_iter().collect();
            for (dname, dspec) in ordered_sub {
                local_queue.push((
                    dname,
                    dspec.version().map(|s| s.to_string()),
                    dspec.path().map(|s| s.to_string()),
                    Some(local_root.clone()),
                ));
            }
        }

        // Detect circular dependencies among local path packages
        detect_local_cycles(&local_packages)?;

        // Ensure `constraints` contains entries for all registry roots (even unconstrained)
        for name in expected_sources.keys() {
            if !local_packages.contains_key(name) {
                constraints.entry(name.clone()).or_default();
            }
        }

        let mut selected: RegistrySelectedMap = BTreeMap::new();
        let mut solver_steps = 0usize;
        let solve_ctx = SolveCtx {
            expected_sources: &expected_sources,
            local_packages: &local_packages,
            sdk_version: &sdk_version,
            project_sdk: &toml.environment.sdk,
            prefer_locked,
            unlocked_pkgs,
        };
        let registry_selected = self
            .backtrack_solve(&constraints, &solve_ctx, &mut selected, &mut solver_steps)
            .await?;

        let prod_reachable =
            collect_transitive_constraints(&prod_roots, &local_packages, &registry_selected);

        let mut resolved = BTreeMap::new();
        for (name, (mut pkg, _)) in local_packages {
            pkg.dev = !prod_reachable.contains(&name);
            resolved.insert(name, pkg);
        }
        for (name, (v_info, _)) in registry_selected {
            ensure_dep_sdk_compatible(
                &name,
                &v_info.version,
                v_info.sdk.as_deref(),
                &toml.environment.sdk,
            )?;
            let mut dep_names: Vec<String> = v_info.dependencies.keys().cloned().collect();
            dep_names.sort();
            resolved.insert(
                name.clone(),
                LockedPackage {
                    version: v_info.version,
                    source: Some("registry".to_string()),
                    checksum: v_info.tarball_sha256,
                    dependencies: dep_names,
                    dev: !prod_reachable.contains(&name),
                },
            );
        }

        Ok(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: resolved,
        })
    }

    async fn build_candidate_list(
        &mut self,
        name: &str,
        reqs: &[VersionConstraint],
        prefer_locked: bool,
        unlocked_pkgs: Option<&HashSet<String>>,
        sdk_version: &Version,
        project_sdk: &str,
    ) -> Result<Vec<VersionInfo>, String> {
        let should_pin = prefer_locked && unlocked_pkgs.is_none_or(|s| !s.contains(name));
        let allow_prerelease = reqs.iter().any(|r| version_req_allows_prerelease(Some(r)));

        let mut candidates = Vec::new();
        let mut seen_versions = HashSet::new();
        let mut sdk_incompatible: Option<(String, String)> = None;
        let mut project_sdk_incompatible: Option<String> = None;

        let mut fetched_registry = self.info_cache.contains_key(name);

        if should_pin
            && let Some(hint) = self.locked_hints.get(name).cloned()
            && hint.source.as_deref() == Some("registry")
            && let Ok(hint_ver) = Version::parse(&hint.version)
            && (hint_ver.pre.is_empty() || allow_prerelease)
            && reqs.iter().all(|r| r.matches(&hint_ver))
        {
            if let Ok(pace_dir) = pace_home_dir() {
                let cache_dir = pace_dir.join("cache");
                if let Some(cached) = read_cached_version_from_dir(
                    &cache_dir,
                    name,
                    &hint.version,
                    hint.checksum.clone(),
                ) && is_sdk_compatible(cached.sdk.as_deref(), sdk_version)
                    && ensure_dep_sdk_compatible(
                        name,
                        &cached.version,
                        cached.sdk.as_deref(),
                        project_sdk,
                    )
                    .is_ok()
                {
                    seen_versions.insert(cached.version.clone());
                    candidates.push(cached);
                }
            }
            if candidates.is_empty() && !self.offline {
                fetched_registry = true;
                let info = self.get_package_info(name).await?;
                if let Some(matched) = info
                    .version_info
                    .iter()
                    .find(|v| !v.yanked && v.version == hint.version)
                    && is_sdk_compatible(matched.sdk.as_deref(), sdk_version)
                    && ensure_dep_sdk_compatible(
                        name,
                        &matched.version,
                        matched.sdk.as_deref(),
                        project_sdk,
                    )
                    .is_ok()
                {
                    seen_versions.insert(matched.version.clone());
                    candidates.push(matched.clone());
                }
            }
        }

        // If a locked candidate matched solely from O(1) cache, skip hitting registry unless needed later.
        if candidates.is_empty() || !should_pin || fetched_registry {
            let info = self.get_package_info(name).await?;
            let mut extra: Vec<(Version, VersionInfo)> = Vec::new();
            for v_info in &info.version_info {
                if v_info.yanked || seen_versions.contains(&v_info.version) {
                    continue;
                }
                let Ok(ver) = Version::parse(&v_info.version) else {
                    continue;
                };
                if !ver.pre.is_empty() && !allow_prerelease {
                    continue;
                }
                if !reqs.iter().all(|r| r.matches(&ver)) {
                    continue;
                }
                if !is_sdk_compatible(v_info.sdk.as_deref(), sdk_version) {
                    if sdk_incompatible.is_none() {
                        sdk_incompatible = Some((
                            v_info.version.clone(),
                            v_info.sdk.clone().unwrap_or_default(),
                        ));
                    }
                    continue;
                }
                if let Err(err) = ensure_dep_sdk_compatible(
                    name,
                    &v_info.version,
                    v_info.sdk.as_deref(),
                    project_sdk,
                ) {
                    if project_sdk_incompatible.is_none() {
                        project_sdk_incompatible = Some(err);
                    }
                    continue;
                }
                extra.push((ver, v_info.clone()));
            }
            extra.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, v_info) in extra {
                seen_versions.insert(v_info.version.clone());
                candidates.push(v_info);
            }
        }

        if candidates.is_empty() {
            if let Some(err) = project_sdk_incompatible {
                return Err(err);
            }
            if let Some((ver, req_sdk)) = sdk_incompatible {
                return Err(format!(
                    "No compatible versions found for '{}' satisfying [{}]: v{} requires Pace SDK {}, but current SDK is {}",
                    name,
                    format_reqs(reqs),
                    ver,
                    req_sdk,
                    sdk_version
                ));
            }
            return Err(format!(
                "Version conflict or missing release: no version of '{}' satisfies constraints [{}]",
                name,
                format_reqs(reqs)
            ));
        }

        Ok(candidates)
    }

    fn backtrack_solve<'a>(
        &'a mut self,
        constraints: &'a HashMap<String, Vec<VersionConstraint>>,
        ctx: &'a SolveCtx<'a>,
        selected: &'a mut RegistrySelectedMap,
        steps: &'a mut usize,
    ) -> Pin<Box<dyn Future<Output = Result<RegistrySelectedMap, String>> + Send + 'a>> {
        let SolveCtx {
            expected_sources,
            local_packages,
            sdk_version,
            project_sdk,
            prefer_locked,
            unlocked_pkgs,
        } = *ctx;
        Box::pin(async move {
            *steps += 1;
            if *steps > MAX_SOLVER_STEPS {
                return Err(
                    "Cyclic or overly complex dependency version constraint graph exceeded solver step limit"
                        .to_string(),
                );
            }

            let next_pkg = constraints
                .keys()
                .filter(|name| !local_packages.contains_key(*name) && !selected.contains_key(*name))
                .min()
                .cloned();

            let Some(name) = next_pkg else {
                return Ok(selected.clone());
            };

            let reqs = constraints.get(&name).cloned().unwrap_or_default();
            let mut candidates = self
                .build_candidate_list(
                    &name,
                    &reqs,
                    prefer_locked,
                    unlocked_pkgs,
                    sdk_version,
                    project_sdk,
                )
                .await?;

            // If only a fast-path locked candidate was tried initially and failed, allow fallback to full registry list
            let had_single_locked = prefer_locked
                && unlocked_pkgs.is_none_or(|s| !s.contains(&name))
                && candidates.len() == 1
                && !self.info_cache.contains_key(&name);

            let mut tried_idx = 0usize;
            let mut last_err: Option<String> = None;

            loop {
                if tried_idx >= candidates.len() {
                    if had_single_locked && !self.offline {
                        // Fetch full registry metadata for fallback candidates
                        if let Ok(info) = self.get_package_info(&name).await {
                            let allow_pre =
                                reqs.iter().any(|r| version_req_allows_prerelease(Some(r)));
                            let first_ver = candidates[0].version.clone();
                            let mut extra: Vec<(Version, VersionInfo)> = info
                                .version_info
                                .into_iter()
                                .filter(|v| !v.yanked && v.version != first_ver)
                                .filter_map(|v| {
                                    let ver = Version::parse(&v.version).ok()?;
                                    if (!ver.pre.is_empty() && !allow_pre)
                                        || !reqs.iter().all(|r| r.matches(&ver))
                                        || !is_sdk_compatible(v.sdk.as_deref(), sdk_version)
                                        || ensure_dep_sdk_compatible(
                                            &name,
                                            &v.version,
                                            v.sdk.as_deref(),
                                            project_sdk,
                                        )
                                        .is_err()
                                    {
                                        return None;
                                    }
                                    Some((ver, v))
                                })
                                .collect();
                            extra.sort_by(|a, b| b.0.cmp(&a.0));
                            if !extra.is_empty() {
                                for (_, v) in extra {
                                    candidates.push(v);
                                }
                                continue;
                            }
                        }
                    }
                    break;
                }

                let cand = candidates[tried_idx].clone();
                tried_idx += 1;

                // Parse dependencies of this candidate and check for immediate compatibility conflicts
                let mut parsed_sub_deps: Vec<(String, VersionConstraint)> = Vec::new();
                let mut sub_conflict: Option<String> = None;
                let mut sorted_deps: BTreeMap<String, String> = BTreeMap::new();
                for (dep_name, dep_ver) in &cand.dependencies {
                    sorted_deps.insert(dep_name.clone(), dep_ver.clone());
                }

                for (dep_name, dep_ver_str) in sorted_deps {
                    let dep_req = match VersionConstraint::parse(&dep_ver_str) {
                        Ok(r) => r,
                        Err(e) => {
                            sub_conflict = Some(format!(
                                "Package '{}' v{} declares invalid version constraint '{}' for '{}': {}",
                                name, cand.version, dep_ver_str, dep_name, e
                            ));
                            break;
                        }
                    };

                    if let Some(DepSource::Local(_)) = expected_sources.get(&dep_name) {
                        if let Some((local_pkg, _)) = local_packages.get(&dep_name)
                            && let Ok(lver) = Version::parse(&local_pkg.version)
                            && !dep_req.matches(&lver)
                        {
                            sub_conflict = Some(format!(
                                "Dependency conflict on local package '{}': v{} does not satisfy '{}' required by '{}' v{}",
                                dep_name, local_pkg.version, dep_ver_str, name, cand.version
                            ));
                            break;
                        }
                    } else if let Some((already_sel, _)) = selected.get(&dep_name)
                        && let Ok(sel_ver) = Version::parse(&already_sel.version)
                        && !dep_req.matches(&sel_ver)
                    {
                        sub_conflict = Some(format!(
                            "Dependency conflict on '{}': '{}' v{} requires '{}', incompatible with selected v{}",
                            dep_name, name, cand.version, dep_ver_str, already_sel.version
                        ));
                        break;
                    }
                    parsed_sub_deps.push((dep_name, dep_req));
                }

                if let Some(err) = sub_conflict {
                    if last_err.is_none() {
                        last_err = Some(err);
                    }
                    continue;
                }

                let mut next_constraints = constraints.clone();
                for (dep_name, dep_req) in &parsed_sub_deps {
                    add_constraint(&mut next_constraints, dep_name, dep_req.clone());
                }
                selected.insert(name.clone(), (cand, parsed_sub_deps));

                match self
                    .backtrack_solve(&next_constraints, ctx, selected, steps)
                    .await
                {
                    Ok(sol) => return Ok(sol),
                    Err(e) => {
                        selected.remove(&name);
                        if last_err.is_none() {
                            last_err = Some(e);
                        }
                    }
                }
            }

            Err(last_err.unwrap_or_else(|| {
                format!(
                    "Version conflict involving '{}' with constraints [{}]",
                    name,
                    format_reqs(&reqs)
                )
            }))
        })
    }

    pub fn write_lockfile(&self, path: &Path, lock: &PaceLock) -> Result<(), String> {
        let toml_str = toml::to_string(lock).map_err(|e| e.to_string())?;
        if let Ok(existing) = fs::read_to_string(path)
            && existing == toml_str
        {
            return Ok(());
        }
        fs::write(path, toml_str).map_err(|e| e.to_string())
    }

    pub fn read_lockfile(path: &Path) -> Result<PaceLock, String> {
        let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
        toml::from_str(&content).map_err(|e| e.to_string())
    }
}

