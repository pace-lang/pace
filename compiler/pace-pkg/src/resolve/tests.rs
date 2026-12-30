    use super::*;

    #[test]
    fn test_sdk_compatibility() {
        let sdk = Version::new(0, 1, 0);
        assert!(is_sdk_compatible(None, &sdk));
        assert!(is_sdk_compatible(Some(">=0.1.0"), &sdk));
        assert!(is_sdk_compatible(Some(">=0.1.0 <1.0.0"), &sdk));
        assert!(is_sdk_compatible(Some("^0.1.0"), &sdk));
        assert!(!is_sdk_compatible(Some(">=0.2.0"), &sdk));
        assert!(!is_sdk_compatible(Some("not-a-semver"), &sdk));
    }

    #[test]
    fn test_minimum_constraint_no_false_positive_on_greater() {
        let gt_req = VersionConstraint::parse(">0.5.0").unwrap();
        let min_v = minimum_constraint_version(&gt_req);
        assert!(gt_req.matches(&min_v));

        let wildcard_req = VersionConstraint::parse("*").unwrap();
        let dep_req = VersionConstraint::parse(">=0.5.0").unwrap();
        assert!(!dep_req.matches(&minimum_constraint_version(&wildcard_req)));
    }

    #[test]
    fn test_ensure_dep_sdk_compatible_rejects_stricter_dep() {
        assert!(ensure_dep_sdk_compatible("semver", "0.1.0", Some(">=0.1.0"), ">=0.1.0").is_ok());
        assert!(ensure_dep_sdk_compatible("semver", "0.1.0", Some(">=0.1.0"), ">=0.2.0").is_ok());
        let err =
            ensure_dep_sdk_compatible("semver", "0.1.0", Some(">=0.2.0"), ">=0.1.0").unwrap_err();
        assert!(err.contains("stricter than this project's [environment].sdk"));
    }

    #[test]
    fn test_cached_info_ignores_tmp_and_files() {
        let dir = std::env::temp_dir().join(format!("pace_cache_scan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("my_pkg-0.2.0")).unwrap();
        fs::write(
            dir.join("my_pkg-0.2.0/pace.toml"),
            "[package]\nname = \"my_pkg\"\nversion = \"0.2.0\"\n\n[environment]\nsdk = \">=0.5.0 <1.0.0\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("my_pkg-0.3.0-alpha.tmp")).unwrap();
        fs::write(dir.join("my_pkg-0.9.0"), "not a directory").unwrap();

        let info = DependencyResolver::read_cached_package_info_from_dir(&dir, "my_pkg").unwrap();
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(info.version_info.len(), 1);
        assert_eq!(info.version_info[0].version, "0.2.0");
        assert_eq!(info.version_info[0].sdk.as_deref(), Some(">=0.5.0 <1.0.0"));
    }

    #[tokio::test]
    async fn test_resolve_prunes_stale_lock_and_follows_local_transitive_deps() {
        let base = std::env::temp_dir().join(format!("pace_local_res_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app_dir = base.join("app");
        let lib_a = base.join("lib_a");
        let lib_b = base.join("lib_b");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&lib_a).unwrap();
        fs::create_dir_all(&lib_b).unwrap();

        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.2.1\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            lib_a.join("pace.toml"),
            "[package]\nname = \"lib_a\"\nversion = \"0.4.2\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_b = { path = \"../lib_b\" }\n",
        )
        .unwrap();
        let app_manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_a = { version = \"^0.4.0\", path = \"../lib_a\" }\n";
        fs::write(app_dir.join("pace.toml"), app_manifest).unwrap();

        let toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mut stale = BTreeMap::new();
        stale.insert(
            "removed_pkg".to_string(),
            LockedPackage {
                version: "1.0.0".to_string(),
                source: Some("registry".to_string()),
                checksum: None,
                dependencies: Vec::new(),
                dev: false,
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: stale,
        });
        let lock = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap();
        let _ = fs::remove_dir_all(&base);

        assert!(!lock.packages.contains_key("removed_pkg"));
        assert_eq!(lock.packages["lib_a"].version, "0.4.2");
        assert_eq!(lock.packages["lib_b"].version, "0.2.1");
        assert!(!lock.packages["lib_a"].dev);
    }

    #[tokio::test]
    async fn test_resolve_update_refreshes_stale_registry_hint() {
        let mut hints = BTreeMap::new();
        hints.insert(
            "demo_pkg".to_string(),
            LockedPackage {
                version: "0.1.0".to_string(),
                source: Some("registry".to_string()),
                checksum: Some("oldsum".to_string()),
                dependencies: Vec::new(),
                dev: false,
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: hints,
        });
        resolver.info_cache.insert(
            "demo_pkg".to_string(),
            RegistryResponse {
                latest_version: Some("0.2.0".to_string()),
                version_info: vec![
                    VersionInfo {
                        version: "0.2.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("breaking".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "0.1.5".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("newsum".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "0.1.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("oldsum".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                        provenance: None,
                    },
                ],
            },
        );

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\ndemo_pkg = \"^0.1.0\"\n",
        )
        .unwrap();

        let pinned = resolver
            .resolve_with_options(&toml, None, true)
            .await
            .unwrap();
        assert_eq!(pinned.packages["demo_pkg"].version, "0.1.0");

        let updated = resolver
            .resolve_with_options(&toml, None, false)
            .await
            .unwrap();
        assert_eq!(updated.packages["demo_pkg"].version, "0.1.5");
        assert_eq!(
            updated.packages["demo_pkg"].checksum.as_deref(),
            Some("newsum")
        );
    }

    #[tokio::test]
    async fn test_backtracking_diamond_and_no_orphans() {
        let mut resolver = DependencyResolver::new();
        // `pkg_a` allows `^1.0.0` of `shared`.
        // `shared 1.5.0` pulls in `orphan_dep`, while `shared 1.3.0` does not.
        // `pkg_b` requires `>=1.0.0 <1.4.0` of `shared`.
        resolver.info_cache.insert(
            "pkg_a".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^1.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "pkg_b".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([(
                        "shared".to_string(),
                        ">=1.0.0 <1.4.0".to_string(),
                    )]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "shared".to_string(),
            RegistryResponse {
                latest_version: Some("1.5.0".to_string()),
                version_info: vec![
                    VersionInfo {
                        version: "1.5.0".to_string(),
                        dependencies: HashMap::from([(
                            "orphan_dep".to_string(),
                            "1.0.0".to_string(),
                        )]),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "1.3.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                ],
            },
        );
        resolver.info_cache.insert(
            "orphan_dep".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::new(),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0 <1.0.0\"\n\n[dependencies]\npkg_a = \"1.0.0\"\npkg_b = \"^1.0.0\"\n",
        )
        .unwrap();

        let lock = resolver
            .resolve_with_options(&toml, None, false)
            .await
            .unwrap();
        assert_eq!(lock.packages["shared"].version, "1.3.0");
        assert!(
            !lock.packages.contains_key("orphan_dep"),
            "Backtracking must not leave orphaned sub-deps of rejected shared 1.5.0"
        );
    }

    #[tokio::test]
    async fn test_diamond_conflict_detected() {
        let mut resolver = DependencyResolver::new();
        resolver.info_cache.insert(
            "pkg_a".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^1.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "pkg_b".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^2.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "shared".to_string(),
            RegistryResponse {
                latest_version: Some("2.0.0".to_string()),
                version_info: vec![
                    VersionInfo {
                        version: "2.0.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "1.0.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                ],
            },
        );

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_a = \"^1.0.0\"\npkg_b = \"^1.0.0\"\n",
        )
        .unwrap();

        let res = resolver.resolve_with_options(&toml, None, false).await;
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("shared"));
    }

    #[tokio::test]
    async fn test_dev_dependencies_flagged_and_shared_dep_stays_non_dev() {
        let mut resolver = DependencyResolver::new();
        resolver.info_cache.insert(
            "runtime_pkg".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^1.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "test_helper".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([
                        ("shared".to_string(), "^1.0.0".to_string()),
                        ("dev_only_sub".to_string(), "^1.0.0".to_string()),
                    ]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        for pkg in ["shared", "dev_only_sub"] {
            resolver.info_cache.insert(
                pkg.to_string(),
                RegistryResponse {
                    latest_version: Some("1.0.0".to_string()),
                    version_info: vec![VersionInfo {
                        version: "1.0.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    }],
                },
            );
        }

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nruntime_pkg = \"^1.0.0\"\n\n[dev-dependencies]\ntest_helper = \"^1.0.0\"\n",
        )
        .unwrap();

        let lock = resolver
            .resolve_with_options(&toml, None, false)
            .await
            .unwrap();
        assert!(!lock.packages["runtime_pkg"].dev);
        assert!(!lock.packages["shared"].dev);
        assert!(lock.packages["test_helper"].dev);
        assert!(lock.packages["dev_only_sub"].dev);
    }

    #[tokio::test]
    async fn test_resolve_for_single_pkg_update_keeps_others_pinned() {
        let mut hints = BTreeMap::new();
        hints.insert(
            "pkg_a".to_string(),
            LockedPackage {
                version: "1.0.0".to_string(),
                source: Some("registry".to_string()),
                checksum: None,
                dependencies: Vec::new(),
                dev: false,
            },
        );
        hints.insert(
            "pkg_b".to_string(),
            LockedPackage {
                version: "1.0.0".to_string(),
                source: Some("registry".to_string()),
                checksum: None,
                dependencies: Vec::new(),
                dev: false,
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: hints,
        });
        for pkg in ["pkg_a", "pkg_b"] {
            resolver.info_cache.insert(
                pkg.to_string(),
                RegistryResponse {
                    latest_version: Some("1.2.0".to_string()),
                    version_info: vec![
                        VersionInfo {
                            version: "1.2.0".to_string(),
                            dependencies: HashMap::new(),
                            tarball_sha256: None,
                            sdk: None,
                            yanked: false,
                            provenance: None,
                        },
                        VersionInfo {
                            version: "1.0.0".to_string(),
                            dependencies: HashMap::new(),
                            tarball_sha256: None,
                            sdk: None,
                            yanked: false,
                            provenance: None,
                        },
                    ],
                },
            );
        }

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_a = \"^1.0.0\"\npkg_b = \"^1.0.0\"\n",
        )
        .unwrap();

        let lock = resolver
            .resolve_for_update(&toml, Path::new("."), Some("pkg_a"))
            .await
            .unwrap();
        assert_eq!(lock.packages["pkg_a"].version, "1.2.0");
        assert_eq!(lock.packages["pkg_b"].version, "1.0.0");
    }

    #[tokio::test]
    async fn test_nested_local_path_rebasing_and_canonical_dedup() {
        let base = std::env::temp_dir().join(format!("pace_local_rebase_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app_dir = base.join("app");
        let libs_a = base.join("libs/a");
        let libs_b = base.join("libs/b");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&libs_a).unwrap();
        fs::create_dir_all(&libs_b).unwrap();

        fs::write(
            libs_b.join("pace.toml"),
            "[package]\nname = \"pkg_b\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            libs_a.join("pace.toml"),
            "[package]\nname = \"pkg_a\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_b = { path = \"../b\" }\n",
        )
        .unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_a = { path = \"../libs/a\" }\npkg_b = { path = \"./../libs/b\" }\n",
        )
        .unwrap();

        let toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mut resolver = DependencyResolver::new();
        let lock = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap();
        assert_eq!(
            lock.packages["pkg_b"].source.as_deref(),
            Some("local+../libs/b")
        );
        assert!(lock.packages.contains_key("pkg_a"));
        assert_eq!(
            app_dir.join("../libs/b").canonicalize().unwrap(),
            libs_b.canonicalize().unwrap()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_local_cycle_name_mismatch_and_fast_path() {
        let base = std::env::temp_dir().join(format!("pace_local_cycle_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app_dir = base.join("app");
        let lib_a = base.join("lib_a");
        let lib_b = base.join("lib_b");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&lib_a).unwrap();
        fs::create_dir_all(&lib_b).unwrap();

        // 1. Cycle: app -> lib_a -> lib_b -> lib_a
        fs::write(
            lib_a.join("pace.toml"),
            "[package]\nname = \"lib_a\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_b = { path = \"../lib_b\" }\n",
        )
        .unwrap();
        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_a = { path = \"../lib_a\" }\n",
        )
        .unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_a = { path = \"../lib_a\" }\n",
        )
        .unwrap();

        let toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mut resolver = DependencyResolver::new();
        let cycle_err = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap_err();
        assert!(
            cycle_err.contains("Circular local dependency"),
            "{}",
            cycle_err
        );

        // 2. Break cycle and test fast-path hit + invalidation on local manifest edit
        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        let lock = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap();
        assert_eq!(lock.version, PACE_LOCK_VERSION);
        assert_eq!(
            lock.packages["lib_a"].dependencies,
            vec!["lib_b".to_string()]
        );

        let cache = crate::cache::CacheManager::new();
        assert!(try_fast_path_lock(&toml, &app_dir, &lock, &cache).is_some());

        // Bump lib_b version -> fast-path must invalidate
        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.2.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        assert!(try_fast_path_lock(&toml, &app_dir, &lock, &cache).is_none());

        // 3. Mismatched dep key vs package.name must fail
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nwrong_key = { path = \"../lib_b\" }\n",
        )
        .unwrap();
        let bad_toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mismatch_err = resolver
            .resolve_from_dir(&bad_toml, &app_dir, true)
            .await
            .unwrap_err();
        assert!(
            mismatch_err.contains("package name must match dependency key"),
            "{}",
            mismatch_err
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn static_index_key_shards_like_crates_io() {
        assert_eq!(static_index_key("a"), "index/1/a.json");
        assert_eq!(static_index_key("io"), "index/2/io.json");
        assert_eq!(static_index_key("jwt"), "index/3/j/jwt.json");
        assert_eq!(static_index_key("semver"), "index/se/mv/semver.json");
        assert_eq!(static_index_key("Pace_HTTP"), "index/pa/ce/pace_http.json");
    }
