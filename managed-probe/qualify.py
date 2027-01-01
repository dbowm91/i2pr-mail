#!/usr/bin/env python3
"""Adapt only the pinned router's test-only signed package harness."""
import pathlib
import sys

path = pathlib.Path(sys.argv[1]) / "crates/i2pr-daemon/src/app_runtime_qualification.rs"
source = path.read_text()
assert source.count("    fn signed_fixture_package_with_capabilities(") == 1
assert source.count('"requested_capabilities": capabilities,') == 1
assert source.count("        expected_datagrams: usize,") == 1
marker = "    async fn wait_for_managed_transcripts("
assert source.count(marker) == 1
source = source.replace(marker, """    #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
    #[tokio::test]
    async fn signed_external_mail_private_sam_wire() {
        let external = std::env::var_os(EXTERNAL_APP_BINARY).expect("external mail probe required");
        let bytes = std::fs::read(external).expect("external static app");
        let scratch = Scratch::new("external-mail");
        let root = scratch.path.join("managed-apps");
        let store = AppStateStore::open(&root).expect("state store opens");
        let app_id = AppId::parse("catalog.mail.samwire").expect("mail probe app id");
        let archive = scratch.path.join("mail.i2prapp");
        let publisher = signed_fixture_package_with_capabilities(&archive, &app_id, &bytes, &["sam"]);
        let installed = store.install_package(&archive).expect("signed probe installs");
        assert_eq!(installed.identity.app_id, app_id);
        store.mutate(|state| {
            state.trusted_publishers.push(publisher.clone());
            state.apps.push(AppPolicy {
                publisher_id: publisher.clone(),
                app_id: app_id.clone(),
                selected: Some(installed.identity.clone()),
                granted_capabilities: vec![Capability::Sam],
                launch_profile: Some(LaunchProfile::Secured),
                autostart: true,
                max_connections: 4,
                resource_ceilings: ResourceCeilings {
                    memory_bytes: Some(512 * 1024 * 1024),
                    open_files: Some(64),
                },
            });
            Ok(())
        }).expect("persist explicit trust and SAM grant");
        let (outcome, _) = run_persistent_catalog(&root, &[app_id], &BTreeSet::new(), 0).await;
        outcome.assert_succeeded("signed secured mail probe");
        assert_eq!(outcome.detail("capabilities"), &serde_json::json!(["Sam"]));
        let rows: Vec<_> = outcome.transcript.iter().filter(|row| row["step"] == "mail-wire").collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["detail"], serde_json::json!({"service":"pop","port":110,"closed":4,"verified":true}));
        assert_eq!(rows[1]["detail"], serde_json::json!({"service":"smtp","port":25,"closed":4,"verified":true}));
        let runtime: Vec<_> = outcome.transcript.iter().filter(|row| row["step"] == "runtime-wire").collect();
        assert_eq!(runtime.len(), 3);
        assert_eq!(runtime[0]["detail"], serde_json::json!({"case":"pop-initial","port":110,"commands":10,"closed":4,"verified":true}));
        assert_eq!(runtime[1]["detail"], serde_json::json!({"case":"pop-reconnect","port":110,"commands":8,"closed":4,"verified":true}));
        assert_eq!(runtime[2]["detail"], serde_json::json!({"case":"smtp-refused","port":25,"commands":6,"closed":4,"verified":true}));
        println!("PASS: signed Secured SAM-only sample; existing codec wire and exact shared runtime transcripts; twenty handles closed; no SMTP DATA or delivery");
    }

""" + marker)
path.write_text(source)
