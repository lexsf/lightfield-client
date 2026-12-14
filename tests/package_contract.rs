//! These contracts deliberately use only this crate's manifest and files.
//! The same tests run from the unpacked Cargo archive outside the checkout.

use std::path::{Path, PathBuf};

fn manifest() -> toml::Value {
    toml::from_str(include_str!("../Cargo.toml")).expect("the crate manifest parses")
}

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn dependency_tables<'a>(
    value: &'a toml::Value,
    tables: &mut Vec<&'a toml::map::Map<String, toml::Value>>,
) {
    if let Some(table) = value.as_table() {
        for (key, child) in table {
            if matches!(
                key.as_str(),
                "dependencies" | "dev-dependencies" | "build-dependencies"
            ) {
                tables.push(child.as_table().expect("dependency section is a table"));
            } else {
                dependency_tables(child, tables);
            }
        }
    }
}

fn has_json_fixture(directory: &Path) -> bool {
    std::fs::read_dir(directory).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                has_json_fixture(&path)
            } else {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            }
        })
    })
}

#[test]
fn manifest_is_standalone_and_targets_crates_io() {
    let manifest = manifest();
    let package = manifest["package"]
        .as_table()
        .expect("package table exists");
    for key in ["name", "version", "edition", "rust-version", "readme"] {
        let value = package[key]
            .as_str()
            .unwrap_or_else(|| panic!("{key} must be owned by this crate"));
        assert!(!value.is_empty(), "{key} must not be empty");
    }
    assert_eq!(package["name"].as_str(), Some("lightfield-client"));
    let registries = package["publish"]
        .as_array()
        .expect("explicit registry list");
    assert_eq!(registries.len(), 1);
    assert_eq!(registries[0].as_str(), Some("crates-io"));
    assert!(!package.contains_key("workspace"));
    assert!(crate_root()
        .join(package["readme"].as_str().unwrap())
        .is_file());
}

#[test]
fn package_includes_both_license_choices() {
    let manifest = manifest();
    assert_eq!(
        manifest["package"]["license"].as_str(),
        Some("MIT OR Apache-2.0")
    );
    // The README also renders as rustdoc, where relative license links break.
    let repository = manifest["package"]["repository"].as_str().unwrap();
    let readme = include_str!("../README.md");
    for file in ["LICENSE-MIT", "LICENSE-APACHE"] {
        let link = format!("]({repository}/blob/main/{file})");
        assert!(readme.contains(&link), "Missing rustdoc link to {file}");
    }

    let mit = include_str!("../LICENSE-MIT");
    assert!(mit.contains("Copyright (c) 2026 Lexi Viripaeff"));
    assert!(mit.contains("Permission is hereby granted"));
    let apache = include_str!("../LICENSE-APACHE");
    assert!(apache.contains("Version 2.0, January 2004"));
    assert!(apache.contains("END OF TERMS AND CONDITIONS"));
}

#[test]
fn all_dependency_versions_resolve_without_workspace_or_sibling_paths() {
    let manifest = manifest();
    let mut tables = Vec::new();
    dependency_tables(&manifest, &mut tables);
    assert!(
        !tables.is_empty(),
        "the client must declare its transport dependencies"
    );
    for table in tables {
        for (name, specification) in table {
            match specification {
                toml::Value::String(version) => assert!(!version.is_empty()),
                toml::Value::Table(detail) => {
                    assert!(
                        !detail.contains_key("workspace"),
                        "{name} inherits a workspace dependency"
                    );
                    assert!(!detail.contains_key("path"), "{name} requires a local path");
                    assert!(
                        !detail.contains_key("git"),
                        "{name} must resolve from the package registry"
                    );
                    assert!(
                        detail
                            .get("version")
                            .and_then(toml::Value::as_str)
                            .is_some_and(|version| !version.is_empty()),
                        "{name} needs its own version requirement"
                    );
                }
                _ => panic!("unsupported dependency specification for {name}"),
            }
        }
    }
}

#[test]
fn package_owns_protocol_tests_fixtures_and_compilable_examples() {
    let root = crate_root();
    for relative in [
        "src/lib.rs",
        "README.md",
        "tests/http_contract.rs",
        "tests/errors.rs",
        "tests/package_contract.rs",
        "examples/build_contact.rs",
    ] {
        assert!(
            root.join(relative).is_file(),
            "missing standalone asset: {relative}"
        );
    }
    assert!(
        has_json_fixture(&root.join("tests/fixtures")),
        "protocol fixtures must travel with the crate"
    );
    let manifest = manifest();
    let includes = manifest["package"]["include"]
        .as_array()
        .expect("explicit package allowlist");
    for required in ["src/**", "tests/**", "examples/**", "README.md"] {
        assert!(
            includes
                .iter()
                .any(|entry| entry.as_str() == Some(required)),
            "package allowlist omits {required}"
        );
    }
}

#[test]
fn direct_dependencies_do_not_pull_application_layers() {
    let manifest = manifest();
    let mut tables = Vec::new();
    dependency_tables(&manifest, &mut tables);
    for table in tables {
        for (name, specification) in table {
            let package_name = specification
                .get("package")
                .and_then(toml::Value::as_str)
                .unwrap_or(name);
            assert!(
                ![
                    "loader-core",
                    "lexiloader-desktop",
                    "rusqlite",
                    "csv",
                    "keyring"
                ]
                .contains(&package_name),
                "application dependency {package_name} crossed the client boundary"
            );
            assert!(
                !package_name.starts_with("tauri"),
                "desktop dependency {package_name} crossed the client boundary"
            );
        }
    }
}

#[test]
fn public_client_can_be_shared_by_independent_async_callers() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<lightfield_client::LightfieldClient>();
}
