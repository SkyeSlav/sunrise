//! Test support with API-owned registration and vocabulary-owned fakes.
pub use mod_vocab::testing::*;

/// Install the platform's instrumentation for this test process, with no mods or test scope.
///
/// A fixture whose mod callbacks run on a thread it does not scope (a worker it starts) calls
/// this before the first callback or worker start: [`with_mods`] scopes only the calling thread,
/// while the instrumentation is process-wide, and a callback entered first would seal it off for
/// every later registration test. Idempotent. Fixtures whose callbacks all run on the test
/// thread use [`with_mods`] instead, which calls this.
pub fn initialize_platform() {
    crate::__private::initialize().expect("test registration requires the mod API runtime");
}

/// Run with these mods and their controller and pose registrations on this thread.
/// The registration probe starts without frozen test Parts. The body can see explicitly
/// installed Parts from its caller; any replacement is restored on scope exit or unwind.
pub fn with_mods<R>(mods: crate::Mods, f: impl FnOnce() -> R) -> R {
    initialize_platform();
    mod_vocab::testing::with_parts_registration_probe(
        mods,
        crate::parts::registered_controllers,
        |mods, (controllers, poses)| {
            mod_vocab::testing::with_controller_tables(controllers, poses, || {
                mod_vocab::testing::with_dispatch(mods, f)
            })
        },
    )
}

/// Run with these mods and their registered Parts (including payload declarations) installed on this thread, restoring prior scopes on exit, refusal or unwind.
pub fn with_registered_mods<R>(mods: crate::Mods, f: impl FnOnce() -> R) -> Result<R, Vec<String>> {
    initialize_platform();
    mod_vocab::testing::with_registered_parts(mods, crate::parts::tests::install_parts_fixture, f)
}

/// The result of running a set of mods through the game's registration collector without
/// installing their Parts or resolving them against game registries.
#[non_exhaustive]
pub struct RegistrationReport {
    /// The Parts and registrations collected by the same registrar used at game startup.
    pub parts: crate::Parts,
    /// Accepted Part attachments, in registration order.
    pub registrations: usize,
    /// Every refusal recorded while the mods registered.
    pub refused: Vec<String>,
    /// Mod IDs whose `Hooks::register` callback did not complete.
    pub failed_mods: Vec<String>,
}

/// Collect registrations for `mods` without starting a game or installing their Parts.
///
/// This runs `Hooks::register` in the supplied order and reports refusals from the game's
/// registration collector. It does not resolve registry keys or validate dimension shapes against
/// a running game's registries and rules.
pub fn collect_registration(mods: &[crate::ModEntry]) -> RegistrationReport {
    initialize_platform();
    let registrar = crate::parts::register_all(mods, |_| true);
    RegistrationReport {
        parts: registrar.parts.into(),
        registrations: registrar.registered,
        refused: registrar.refused,
        failed_mods: registrar.failed_mods,
    }
}

/// Files staged by the native builder for one package. The builder has already checked the
/// runtime hashes and the content paths and namespaces.
#[doc(hidden)]
pub struct RegistrationProbeFiles<'a> {
    id: &'a str,
    runtime: Option<&'a [&'a str]>,
    content: &'a [&'a str],
}

impl<'a> RegistrationProbeFiles<'a> {
    /// Describe the staged, validated files of one package.
    pub fn new(id: &'a str, runtime: Option<&'a [&'a str]>, content: &'a [&'a str]) -> Self {
        Self {
            id,
            runtime,
            content,
        }
    }
}

/// Set up the build-time registration snapshot and return a reader of installation-specific
/// getters that the probe could not answer.
#[doc(hidden)]
pub fn prepare_registration_probe(
    package_root: &std::path::Path,
    dist: crate::Dist,
    game_version: &str,
    packages: &[RegistrationProbeFiles<'_>],
) -> Result<impl FnOnce() -> Vec<String> + use<>, String> {
    use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

    struct RuntimeFiles {
        names: Vec<String>,
        files: BTreeMap<String, (Vec<u8>, PathBuf)>,
    }

    impl crate::RuntimeFileSource for RuntimeFiles {
        fn names(&self) -> &[String] {
            &self.names
        }

        fn file(&self, name: &str) -> Option<&[u8]> {
            self.files.get(name).map(|(bytes, _)| bytes.as_slice())
        }

        fn path(&self, name: &str) -> Result<&std::path::Path, crate::RuntimePathError> {
            self.files
                .get(name)
                .map(|(_, path)| path.as_path())
                .ok_or(crate::RuntimePathError::NotListed)
        }
    }

    struct ContentFiles {
        root: PathBuf,
        names: Arc<[String]>,
    }

    impl crate::PackageFileSource for ContentFiles {
        fn names(&self) -> Result<Arc<[String]>, String> {
            Ok(self.names.clone())
        }

        fn read(&self, name: &str) -> Result<Vec<u8>, crate::PackageReadError> {
            std::fs::read(self.root.join(name)).map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    crate::PackageReadError::NotFound
                } else {
                    crate::PackageReadError::Read(error.to_string())
                }
            })
        }
    }

    let mut runtime = BTreeMap::<_, Arc<dyn crate::RuntimeFileSource>>::new();
    let mut content = BTreeMap::<_, Arc<dyn crate::PackageFileSource>>::new();
    for package in packages {
        let root = package_root.join(package.id);
        if let Some(names) = package.runtime {
            let files = names
                .iter()
                .map(|name| {
                    let path = root.join("runtime").join(name);
                    let bytes = std::fs::read(&path)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    Ok(((*name).to_owned(), (bytes, path)))
                })
                .collect::<Result<_, String>>()?;
            runtime.insert(
                package.id.to_owned(),
                Arc::new(RuntimeFiles {
                    names: names.iter().map(|name| (*name).to_owned()).collect(),
                    files,
                }),
            );
        }
        content.insert(
            package.id.to_owned(),
            Arc::new(ContentFiles {
                root,
                names: package
                    .content
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect(),
            }),
        );
    }
    let accesses = Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::new()));
    let dir = crate::InstanceDirectory::from_path(package_root)
        .ok_or("the build host has no supported path encoding")?;
    crate::__private::install_registration_data(
        crate::__private::RegistrationData::new(
            BTreeMap::new(),
            BTreeMap::new(),
            dir,
            crate::RuntimeEnvironment::new(dist, game_version.to_owned(), String::new(), false),
        )
        .with_runtime_files(runtime)
        .with_package_files(content)
        .with_probe_accesses(accesses.clone()),
    );
    Ok(move || {
        std::mem::take(
            &mut *accesses
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
        .into_iter()
        .collect()
    })
}

/// Install explicit raw serializer/type pairs for resource-loader fixtures.
/// Each listed ID is declared in both independent registries by its namespace owner.
pub fn with_recipe_types<R>(ids: &[&'static str], f: impl FnOnce() -> R) -> R {
    struct RawTypes(Vec<&'static str>);
    #[mod_api::__subscriptions]
    impl crate::Hooks for RawTypes {
        fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
            for id in &self.0 {
                r.register_recipe_type(id);
                r.register_raw_recipe_serializer(id, id);
            }
        }
    }
    let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
    for id in ids {
        groups
            .entry(id.split_once(':').unwrap().0)
            .or_default()
            .push(*id);
    }
    let entries: Vec<_> = groups
        .into_iter()
        .map(|(ns, ids)| crate::ModEntry::new(ns, Box::new(RawTypes(ids))))
        .collect();
    with_registered_mods(entries.into(), f).unwrap()
}

#[cfg(test)]
#[test]
fn custom_test_host_lends_a_profile_fixture() {
    use crate::{
        Backend, BackendRef, GameProfile, Host, PlayerRef,
        prelude::{PlayerSessionBackend, PlayersHost},
    };

    struct ProfileHost(GameProfileFixture);
    impl PlayerSessionBackend for ProfileHost {
        fn player_profile(&self, _: PlayerRef) -> Option<GameProfile<'_>> {
            Some(self.0.profile())
        }
    }
    impl Backend for ProfileHost {}
    impl Host for ProfileHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(crate::__private::backend_ref(self))
        }
    }
    crate::impl_host_areas!(ProfileHost);
    crate::impl_backend_areas!(ProfileHost, except(player_session));

    let mut fake = FakeHost::new();
    fake.join(42, 4);
    let player = fake.player(42).unwrap();
    let host = ProfileHost(GameProfileFixture::new(
        42,
        "Alex",
        [
            ("textures".into(), "skin".into(), Some("signature".into())),
            ("fixture".into(), "unsigned".into(), None),
        ],
    ));
    let profile = player.profile(&host).unwrap();
    assert_eq!((profile.uuid, profile.name), (42, "Alex"));
    assert_eq!(
        profile
            .properties()
            .map(|row| (row.name, row.value, row.signature))
            .collect::<Vec<_>>(),
        [
            ("textures", "skin", Some("signature")),
            ("fixture", "unsigned", None),
        ]
    );
}

#[cfg(test)]
#[test]
fn a_mod_scope_does_not_freeze_the_next_scopes_registration() {
    struct Stat;
    #[mod_api::__subscriptions]
    impl crate::Hooks for Stat {
        fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
            r.register_custom_stat("steps").unwrap();
        }
    }

    for id in ["first", "second"] {
        let mods: crate::Mods = vec![crate::ModEntry::new(id, Box::new(Stat))].into();
        with_mods(mods.clone(), || {
            crate::__private::part_tests::install_parts_fixture(&mods).unwrap();
            assert_eq!(
                mod_vocab::__private::custom_stat_declarations(),
                [format!("{id}:steps")]
            );
        });
    }
}

#[cfg(test)]
#[test]
fn with_registered_mods_restores_prior_parts_on_exit_refusal_and_unwind() {
    struct Stat(&'static str);
    #[mod_api::__subscriptions]
    impl crate::Hooks for Stat {
        fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
            r.register_custom_stat(self.0).unwrap();
        }
    }
    struct DuplicateStat;
    #[mod_api::__subscriptions]
    impl crate::Hooks for DuplicateStat {
        fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
            let _ = r.register_custom_stat("dup");
            let _ = r.register_custom_stat("dup");
        }
    }

    let outer: crate::Mods = vec![crate::ModEntry::new("outer", Box::new(Stat("one")))].into();
    let inner: crate::Mods = vec![crate::ModEntry::new("inner", Box::new(Stat("two")))].into();
    let bad: crate::Mods = vec![crate::ModEntry::new("bad", Box::new(DuplicateStat))].into();

    with_registered_mods(outer, || {
        assert_eq!(
            mod_vocab::__private::custom_stat_declarations(),
            ["outer:one"]
        );
        with_registered_mods(inner.clone(), || {
            assert_eq!(
                mod_vocab::__private::custom_stat_declarations(),
                ["inner:two"]
            );
        })
        .unwrap();
        assert_eq!(
            mod_vocab::__private::custom_stat_declarations(),
            ["outer:one"]
        );
        assert!(with_registered_mods(bad, || unreachable!()).is_err());
        assert_eq!(
            mod_vocab::__private::custom_stat_declarations(),
            ["outer:one"]
        );
        let unwound = std::panic::catch_unwind(|| {
            let panicked: crate::Mods =
                vec![crate::ModEntry::new("inner", Box::new(Stat("two")))].into();
            let _ = with_registered_mods(panicked, || panic!("boom"));
        });
        assert!(unwound.is_err());
        assert_eq!(
            mod_vocab::__private::custom_stat_declarations(),
            ["outer:one"]
        );
    })
    .unwrap();
    assert!(mod_vocab::__private::custom_stat_declarations().is_empty());
}

#[cfg(test)]
#[test]
fn collect_registration_returns_refusals_from_the_game_collector() {
    struct Duplicate;
    #[mod_api::__subscriptions]
    impl crate::Hooks for Duplicate {
        fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
            let _ = r.register_custom_stat("duplicate");
            let _ = r.register_custom_stat("duplicate");
            r.add_dimension("pocket", crate::DimensionSettings::default());
        }
    }

    let mods = [crate::ModEntry::new(
        "test_registration",
        Box::new(Duplicate),
    )];
    let report = collect_registration(&mods);

    assert!(
        report.refused.iter().any(|refusal| {
            refusal.contains("test_registration") && refusal.contains("duplicate")
        })
    );
    assert!(
        report
            .refused
            .iter()
            .all(|refusal| !refusal.contains("build height the game refuses"))
    );

    struct Panicking;
    #[mod_api::__subscriptions]
    impl crate::Hooks for Panicking {
        fn register(&self, _: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
            panic!("registration failed");
        }
    }

    let mods = [crate::ModEntry::new(
        "test_panicking_registration",
        Box::new(Panicking),
    )];
    let report = collect_registration(&mods);
    assert_eq!(report.failed_mods, ["test_panicking_registration"]);
}
