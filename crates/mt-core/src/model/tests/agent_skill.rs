use super::super::*;
use super::revision_disclosure;

#[test]
fn agent_skill_request_keeps_disclosure_and_payload_exactly_aligned() {
    struct RecordingProviderAdapter {
        endpoint: EndpointIdentity,
        entries: Vec<(String, u64, String, Vec<u8>)>,
    }

    impl AgentSkillProviderAdapter for RecordingProviderAdapter {
        type Error = std::convert::Infallible;

        fn endpoint(&self) -> &EndpointIdentity {
            &self.endpoint
        }

        fn send(&mut self, request: AgentSkillProviderRequest<'_>) -> Result<(), Self::Error> {
            self.entries = request
                .entries()
                .iter()
                .map(|entry| {
                    (
                        entry.file().normalized_relative_path().to_owned(),
                        entry.file().byte_size(),
                        entry.file().inclusion_reason().to_owned(),
                        entry.bytes().to_vec(),
                    )
                })
                .collect();
            Ok(())
        }
    }

    let request = AgentSkillRequest::new(
        vec![
            AgentSkillRequestEntry::new(
                "references\\guide.md",
                "referenced support",
                b"guide bytes".to_vec(),
            )
            .unwrap(),
            AgentSkillRequestEntry::new(
                ".//SKILL.md",
                "entrypoint",
                b"sentinel source body".to_vec(),
            )
            .unwrap(),
        ],
        vec![AgentSkillOmission::new("references/private.md", "excluded by policy").unwrap()],
    )
    .unwrap();
    let inventory = request.inventory();
    assert_eq!(
        inventory.total_byte_size(),
        u64::try_from(b"guide bytes".len() + b"sentinel source body".len()).unwrap()
    );
    assert!(inventory.is_partial());
    assert_eq!(inventory.omissions().len(), 1);
    assert_eq!(
        inventory.omissions()[0].normalized_relative_path(),
        "references/private.md"
    );
    assert_eq!(inventory.omissions()[0].reason(), "excluded by policy");
    assert_eq!(inventory.files()[0].normalized_relative_path(), "SKILL.md");
    assert_eq!(
        inventory.files()[1].normalized_relative_path(),
        "references/guide.md"
    );
    assert_eq!(
        inventory.files()[1].inclusion_reason(),
        "referenced support"
    );

    let payload = request.payload_entries();
    assert_eq!(payload.len(), inventory.files().len());
    for (entry, disclosed) in payload.iter().zip(inventory.files()) {
        assert_eq!(entry.file(), disclosed);
        assert_eq!(
            u64::try_from(entry.bytes().len()).unwrap(),
            disclosed.byte_size()
        );
    }
    assert_eq!(payload[0].bytes(), b"sentinel source body");
    assert_eq!(payload[1].bytes(), b"guide bytes");
    assert!(
        payload
            .iter()
            .all(|entry| entry.file().normalized_relative_path() != "private.txt")
    );
    assert!(!format!("{request:?}").contains("sentinel source body"));

    let disclosure = request.disclosure(
        ModelOperation::Review,
        EndpointIdentity::parse(Provider::OpenAiResponses, None).unwrap(),
    );
    assert!(disclosure.protocol_framing_crosses_boundary());
    assert!(disclosure.disclosed_source_content_crosses_boundary());
    assert_eq!(disclosure.scope(), &request.outbound_scope());
    let disclosed = disclosure.scope().agent_skill_inventory().unwrap();
    assert!(disclosed.is_partial());
    assert_eq!(disclosed.files().len(), 2);

    let mut adapter = RecordingProviderAdapter {
        endpoint: disclosure.endpoint().clone(),
        entries: Vec::new(),
    };
    let mismatched_disclosure = ModelRequestDisclosure::new(
        ModelOperation::Review,
        disclosure.endpoint().clone(),
        OutboundScope::document(1),
    );
    let mut mismatched_consent =
        ConsentCapability::from_decision(&mismatched_disclosure, ConsentDecision::Approve);
    let mismatched_authorization = mismatched_consent
        .authorize(&mismatched_disclosure)
        .unwrap();
    assert_eq!(
        request.send_with(&disclosure, mismatched_authorization, &mut adapter),
        Err(AgentSkillSendError::AuthorizationMismatch)
    );
    assert!(adapter.entries.is_empty());

    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    let authorization = consent.authorize(&disclosure).unwrap();
    let mut wrong_endpoint_adapter = RecordingProviderAdapter {
        endpoint: EndpointIdentity::parse(Provider::AnthropicMessages, None).unwrap(),
        entries: Vec::new(),
    };
    assert_eq!(
        request.send_with(&disclosure, authorization, &mut wrong_endpoint_adapter),
        Err(AgentSkillSendError::AuthorizationMismatch)
    );
    assert!(wrong_endpoint_adapter.entries.is_empty());

    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    let authorization = consent.authorize(&disclosure).unwrap();
    request
        .send_with(&disclosure, authorization, &mut adapter)
        .unwrap();
    assert_eq!(adapter.entries.len(), disclosed.files().len());
    for (sent, file) in adapter.entries.iter().zip(disclosed.files()) {
        assert_eq!(sent.0, file.normalized_relative_path());
        assert_eq!(sent.1, file.byte_size());
        assert_eq!(sent.2, file.inclusion_reason());
    }
    assert_eq!(adapter.entries[0].3, b"sentinel source body");
    assert_eq!(adapter.entries[1].3, b"guide bytes");
    assert!(adapter.entries.iter().all(|entry| entry.0 != "private.txt"));
}

#[test]
fn agent_skill_request_rejects_unsafe_or_ambiguous_paths() {
    for raw in [
        "",
        "../secret",
        "C:\\secret",
        "./C:/secret",
        "/absolute",
        "foo/../../bar",
    ] {
        assert!(matches!(
            AgentSkillRequestEntry::new(raw, "support", vec![1]),
            Err(AgentSkillInventoryError::InvalidRelativePath)
        ));
    }
    let duplicate = AgentSkillRequest::new(
        vec![
            AgentSkillRequestEntry::new("./references/guide.md", "support", vec![1]).unwrap(),
            AgentSkillRequestEntry::new("references\\guide.md", "support", vec![2]).unwrap(),
        ],
        Vec::new(),
    );
    assert!(matches!(
        duplicate,
        Err(AgentSkillInventoryError::DuplicatePath)
    ));

    let included_and_omitted = AgentSkillRequest::new(
        vec![AgentSkillRequestEntry::new("SKILL.md", "entrypoint", vec![1]).unwrap()],
        vec![AgentSkillOmission::new("./SKILL.md", "excluded").unwrap()],
    );
    assert!(matches!(
        included_and_omitted,
        Err(AgentSkillInventoryError::DuplicatePath)
    ));
}

#[test]
fn source_bytes_default_to_metadata_for_non_utf8_and_raw_requires_opt_in() {
    let binary = AgentSkillRequestEntry::from_source_bytes(
        "assets\\blob.bin",
        "support asset",
        vec![0xff, 0x00, 0x80],
    )
    .unwrap();
    assert!(binary.is_metadata_only());
    assert!(binary.payload_bytes().is_none());
    assert!(binary.bytes().is_empty());
    assert_eq!(binary.file().normalized_relative_path(), "assets/blob.bin");
    assert_eq!(binary.file().byte_size(), 3);
    assert_eq!(
        binary.file().sha256_hex(),
        "ef192b7af54e943f206ab27075ec1805384c972c9959fc5820f1fa7d5268fcef"
    );

    let explicit = AgentSkillRequestEntry::new(
        "assets/blob.bin",
        "explicitly selected binary",
        vec![0xff, 0x00, 0x80],
    )
    .unwrap();
    assert_eq!(explicit.content_kind(), AgentSkillContentKind::ExplicitRaw);
    assert_eq!(explicit.payload_bytes(), Some(&[0xff, 0x00, 0x80][..]));

    let text = AgentSkillRequestEntry::from_source_bytes(
        "docs/readme.md",
        "support text",
        "中文 text".as_bytes().to_vec(),
    )
    .unwrap();
    assert_eq!(text.content_kind(), AgentSkillContentKind::Utf8Text);
    assert_eq!(text.payload_bytes(), Some("中文 text".as_bytes()));
}

#[test]
fn skill_source_limits_apply_per_file_and_in_aggregate() {
    let at_file_limit = AgentSkillRequestEntry::from_source_bytes(
        "at-limit.md",
        "support",
        vec![b'x'; AGENT_SKILL_MAX_FILE_BYTES],
    )
    .unwrap();
    assert_eq!(
        at_file_limit.file().byte_size(),
        AGENT_SKILL_MAX_FILE_BYTES as u64
    );

    assert!(matches!(
        AgentSkillRequestEntry::from_source_bytes(
            "too-large.md",
            "support",
            vec![b'x'; AGENT_SKILL_MAX_FILE_BYTES + 1],
        ),
        Err(AgentSkillInventoryError::FileTooLarge)
    ));

    let entries = (0..8)
        .map(|index| {
            AgentSkillRequestEntry::from_source_bytes(
                format!("part-{index}.md"),
                "support",
                vec![b'x'; AGENT_SKILL_MAX_FILE_BYTES],
            )
            .unwrap()
        })
        .collect();
    let request = AgentSkillRequest::new(entries, Vec::new()).unwrap();
    assert_eq!(
        request.inventory().total_byte_size(),
        AGENT_SKILL_MAX_TOTAL_BYTES as u64
    );

    let entries = (0..9)
        .map(|index| {
            AgentSkillRequestEntry::from_source_bytes(
                format!("part-{index}.md"),
                "support",
                vec![b'x'; AGENT_SKILL_MAX_FILE_BYTES],
            )
            .unwrap()
        })
        .collect();
    assert!(matches!(
        AgentSkillRequest::new(entries, Vec::new()),
        Err(AgentSkillInventoryError::AggregateTooLarge)
    ));
}

#[test]
fn package_order_is_normalized_and_compared_by_utf8_path_bytes() {
    let request = AgentSkillRequest::new(
        vec![
            AgentSkillRequestEntry::new("z\\b.md", "support", b"z".to_vec()).unwrap(),
            AgentSkillRequestEntry::new("./a\\é.md", "support", b"unicode".to_vec()).unwrap(),
            AgentSkillRequestEntry::new("a/z.md", "support", b"ascii".to_vec()).unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let paths = request
        .inventory()
        .files()
        .iter()
        .map(AgentSkillFile::normalized_relative_path)
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["a/z.md", "a/é.md", "z/b.md"]);
    assert!(
        request
            .inventory()
            .files()
            .windows(2)
            .all(|pair| pair[0].normalized_relative_path_bytes()
                <= pair[1].normalized_relative_path_bytes())
    );
}

#[test]
fn source_frame_is_length_delimited_and_metadata_entries_are_hashed_without_raw_bytes() {
    let entry = AgentSkillRequestEntry::new(
        "./refs\\guide.bin",
        "explicit support",
        vec![0xff, 0x00, 0x01],
    )
    .unwrap();
    let frame = entry.length_delimited_frame();
    let path_length = u64::from_be_bytes(frame[..8].try_into().unwrap()) as usize;
    assert_eq!(&frame[8..8 + path_length], b"refs/guide.bin");
    let content_length_offset = 8 + path_length;
    let content_length = u64::from_be_bytes(
        frame[content_length_offset..content_length_offset + 8]
            .try_into()
            .unwrap(),
    ) as usize;
    assert_eq!(content_length, 3);
    assert_eq!(
        &frame[content_length_offset + 8..content_length_offset + 8 + content_length],
        &[0xff, 0x00, 0x01]
    );

    let metadata = AgentSkillRequestEntry::from_source_bytes(
        "refs/blob.bin",
        "binary support",
        vec![0xff, 0x00, 0x01],
    )
    .unwrap();
    let metadata_frame = metadata.length_delimited_frame();
    let metadata_path_length = u64::from_be_bytes(metadata_frame[..8].try_into().unwrap()) as usize;
    assert_eq!(
        &metadata_frame[8..8 + metadata_path_length],
        b"refs/blob.bin"
    );
    let metadata_content_offset = 8 + metadata_path_length;
    let metadata_content_length = u64::from_be_bytes(
        metadata_frame[metadata_content_offset..metadata_content_offset + 8]
            .try_into()
            .unwrap(),
    ) as usize;
    assert_eq!(
        metadata_content_length,
        b"markturbo-agent-skill-metadata-v1\0".len() + 8 + 64
    );
    assert_ne!(
        &metadata_frame[metadata_content_offset + 8..],
        &[0xff, 0x00, 0x01]
    );
    let changed_metadata = AgentSkillRequestEntry::from_source_bytes(
        "refs/blob.bin",
        "binary support",
        vec![0xfe, 0x00, 0x01],
    )
    .unwrap();
    assert_ne!(metadata_frame, changed_metadata.length_delimited_frame());

    let raw_frame_length = entry.length_delimited_frame().len();
    let request = AgentSkillRequest::new(vec![entry, metadata], Vec::new()).unwrap();
    let proof = request.payload_proof();
    assert!(proof.is_exact());
    assert_eq!(proof.inventory_file_count(), 2);
    assert_eq!(proof.payload_entry_count(), 2);
    assert_eq!(proof.metadata_only_entry_count(), 1);
    assert_eq!(proof.raw_content_bytes(), 3);
    assert_eq!(
        proof.framed_payload_bytes(),
        (raw_frame_length + metadata_frame.len()) as u64
    );
    assert_eq!(
        request.framed_payload().len(),
        proof.framed_payload_bytes() as usize
    );
}

#[test]
fn skill_context_keeps_inventory_consent_and_rejects_unbound_or_revision_scope() {
    let request = AgentSkillRequest::new(
        vec![
            AgentSkillRequestEntry::from_source_bytes("SKILL.md", "entrypoint", b"skill".to_vec())
                .unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let source_scope = request.outbound_scope();
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, None).unwrap();
    let source = ModelRequestDisclosure::new(
        ModelOperation::Review,
        endpoint.clone(),
        source_scope.clone(),
    );
    let combined = request
        .with_effective_agent_context(vec!["AGENTS.md".to_owned()], [1; 32])
        .unwrap();
    let disclosure = combined.disclosure(ModelOperation::Review, endpoint.clone());
    assert_eq!(
        disclosure.scope().agent_skill_inventory(),
        source.scope().agent_skill_inventory()
    );
    assert_eq!(
        disclosure.scope().effective_context_sources(),
        ["AGENTS.md"]
    );
    let mut consent = ConsentCapability::from_decision(&source, ConsentDecision::Approve);
    assert_eq!(
        consent.authorize(&disclosure).unwrap_err(),
        ConsentError::Mismatch
    );
    let mut unbound = source_scope;
    unbound.push_unbound_skill_context_source_for_test("AGENTS.md".to_owned());
    let unbound = ModelRequestDisclosure::new(ModelOperation::Review, endpoint.clone(), unbound);
    let mut consent = ConsentCapability::from_decision(&unbound, ConsentDecision::Approve);
    assert_eq!(
        consent.authorize(&unbound).unwrap_err(),
        ConsentError::Rejected(ModelRequestDisclosureError::ReviewEffectiveAgentContext)
    );
    let revision = revision_disclosure(endpoint, combined.outbound_scope(), [2; 32], [3; 32]);
    let mut consent = ConsentCapability::from_decision(&revision, ConsentDecision::Approve);
    assert_eq!(
        consent.authorize(&revision).unwrap_err(),
        ConsentError::Rejected(ModelRequestDisclosureError::RevisionScopeNotAllowed)
    );
}
