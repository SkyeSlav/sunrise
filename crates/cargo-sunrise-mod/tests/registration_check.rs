#[path = "support/own_sdk.rs"]
mod own_sdk;

use own_sdk::{OwnSdkScratch, passed};
use std::fs;

#[test]
#[ignore = "daily"]
fn check_validates_registration_refusals_and_incomplete_execution() {
    let scratch = OwnSdkScratch::new();
    let tool = |dir: &std::path::Path, args: &[&str]| scratch.tool_output(dir, args, None);

    // A valid cross-mod Part attaches to the dependency's own type.
    let owner = scratch.new_native_mod(
        "reg_owner",
        r#"
#[derive(Default)]
struct Owner;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for Owner {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        r.block_entity_type("press").blocks(&["reg_owner:press"]).build();
    }
}
"#,
    );
    let valid = scratch.new_native_mod(
        "valid_reg",
        r#"
#[derive(Default)]
struct ValidMod;

struct PressPart;

#[mod_api::sunrise_part]
impl mod_api::BlockPart for PressPart {}

#[mod_api::sunrise_part]
impl mod_api::BlockEntityPart for PressPart {}

#[mod_api::sunrise_mod]
impl mod_api::Hooks for ValidMod {
    fn register(&self, r: &mut dyn mod_api::Registrar, cx: &mod_api::RegistrationContext) {
        assert_eq!(cx.dist(), mod_api::Dist::Client);
        let key = r.block_entity_type_key("reg_owner:press");
        r.block_entity_part(&key, PressPart).unwrap();
    }
}
"#,
    );
    let manifest = valid.join("sunrise-mod.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        format!("{text}\n[dependencies]\nreg_owner = '*'\n"),
    )
    .unwrap();
    let args = ["check", "--with", owner.to_str().unwrap()];
    passed(tool(&valid, &args));

    let runtime = scratch.new_native_mod(
        "reg_runtime",
        r#"
#[derive(Default)]
struct Reader;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for Reader {
    fn register(&self, _: &mut dyn mod_api::Registrar, cx: &mod_api::RegistrationContext) {
        let files = cx.runtime_files("reg_runtime").unwrap();
        assert_eq!(files.file("fixture.bin"), Some(b"packaged fixture".as_slice()));
        assert_eq!(std::fs::read(files.file_path("fixture.bin").unwrap()).unwrap(), b"packaged fixture");
    }
}
"#,
    );
    let manifest = runtime.join("sunrise-mod.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let bytes = b"packaged fixture";
    let hash = sunrise_mod_package::manifest::sha512_of(bytes);
    fs::write(
        &manifest,
        format!("{text}\n[runtime]\n'fixture.bin' = '{hash}'\n"),
    )
    .unwrap();
    fs::create_dir(runtime.join("runtime")).unwrap();
    fs::write(runtime.join("runtime/fixture.bin"), bytes).unwrap();
    passed(tool(&runtime, &["check"]));

    let needs_game = scratch.new_native_mod(
        "needs_game",
        r#"
#[derive(Default)]
struct Reader;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for Reader {
    fn register(&self, _: &mut dyn mod_api::Registrar, cx: &mod_api::RegistrationContext) {
        assert!(cx.instance_dir().is_some());
    }
}
"#,
    );
    let skipped = tool(&needs_game, &["check"]);
    let stderr = String::from_utf8_lossy(&skipped.stderr).into_owned();
    passed(skipped);
    assert!(
        stderr.contains("registration probe skipped") && stderr.contains("instance_dir"),
        "{stderr}"
    );

    let chest = scratch.new_native_mod(
        "chest_coverage",
        r#"
use mod_api::prelude::*;
#[derive(Default)]
struct Reader;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for Reader {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let chest = r.block_key("minecraft:chest");
        assert!(r.is_block_capability_registered(&mod_api::ITEMS, &chest));
    }
}
"#,
    );
    let skipped = tool(&chest, &["check"]);
    let stderr = String::from_utf8_lossy(&skipped.stderr).into_owned();
    passed(skipped);
    assert!(
        stderr.contains("registration probe skipped")
            && stderr.contains("chest_coverage: capability coverage"),
        "{stderr}"
    );

    // 2. Named refusal fails `check` and names the mod and refusal.
    fs::write(
        valid.join("src/lib.rs"),
        r#"
#[derive(Default)]
struct RefusedMod;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for RefusedMod {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let _ = r.register_custom_stat("dup");
        let _ = r.register_custom_stat("dup");
    }
}
"#,
    )
    .unwrap();
    let refused = tool(&valid, &args);
    assert!(
        !refused.status.success(),
        "expected duplicate registration to fail check:\n{}\n{}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("valid_reg") && stderr.contains("dup"),
        "{stderr}"
    );

    // 3. Incomplete execution (early `std::process::exit(0)` in `register`) fails `check`.
    fs::write(
        valid.join("src/lib.rs"),
        r#"
#[derive(Default)]
struct EarlyExitMod;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for EarlyExitMod {
    fn register(&self, _: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        std::process::exit(0);
    }
}
"#,
    )
    .unwrap();
    let incomplete = tool(&valid, &args);
    assert!(
        !incomplete.status.success(),
        "expected early exit(0) in register to fail check:\n{}\n{}",
        String::from_utf8_lossy(&incomplete.stdout),
        String::from_utf8_lossy(&incomplete.stderr)
    );
    let stderr = String::from_utf8_lossy(&incomplete.stderr);
    assert!(
        stderr.contains("before completing") || stderr.contains("completion report"),
        "{stderr}"
    );
}
