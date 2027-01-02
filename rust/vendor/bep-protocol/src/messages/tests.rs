use super::*;

#[test]
fn test_hello_encode_decode() {
    let hello = Hello {
        device_name: "test-device".to_string(),
        client_name: "syncthing-rust".to_string(),
        client_version: "0.1.0".to_string(),
        num_connections: 1,
        timestamp: 1234567890,
    };

    let encoded = hello.encode_to_vec();
    let decoded = Hello::decode(encoded.as_slice()).unwrap();

    assert_eq!(decoded.device_name, hello.device_name);
    assert_eq!(decoded.client_name, hello.client_name);
    assert_eq!(decoded.client_version, hello.client_version);
    assert_eq!(decoded.num_connections, hello.num_connections);
    assert_eq!(decoded.timestamp, hello.timestamp);
}

#[test]
fn test_hello_default_rust_client() {
    let hello = Hello::default_rust_client();
    assert_eq!(hello.client_name, "syncthing-rust");
    assert_eq!(hello.client_version, "0.1.0");
    assert_eq!(hello.num_connections, 1);
}

#[test]
fn test_hello_new() {
    let hello = Hello::new("my-device", "test-client", "1.0.0");
    assert_eq!(hello.device_name, "my-device");
    assert_eq!(hello.client_name, "test-client");
    assert_eq!(hello.client_version, "1.0.0");
    assert_eq!(hello.num_connections, 1);
    assert!(hello.timestamp > 0);
}

#[test]
fn test_empty_hello() {
    let hello = Hello {
        device_name: String::new(),
        client_name: String::new(),
        client_version: String::new(),
        num_connections: 0,
        timestamp: 0,
    };

    let encoded = hello.encode_to_vec();
    assert!(encoded.is_empty());
}

#[test]
fn test_request_roundtrip() {
    let req = Request {
        id: 42,
        folder: "default".to_string(),
        name: "test.txt".to_string(),
        offset: 1024,
        size: 256,
        hash: vec![0xab, 0xcd],
        from_temporary: false,
        block_no: 0,
    };
    let encoded = encode_message(&req).unwrap();
    let decoded: Request = decode_message(&encoded).unwrap();
    assert_eq!(req, decoded);
}

#[test]
fn test_response_roundtrip() {
    let resp = Response {
        id: 7,
        data: vec![1, 2, 3, 4],
        code: ErrorCode::NoError as i32,
    };
    let encoded = encode_message(&resp).unwrap();
    let decoded: Response = decode_message(&encoded).unwrap();
    assert_eq!(resp, decoded);
}

#[test]
fn test_index_roundtrip() {
    let idx = Index {
        folder: "default".to_string(),
        files: vec![WireFileInfo {
            name: "foo".to_string(),
            r#type: FileInfoType::File as i32,
            size: 100,
            permissions: 0o644,
            modified_s: 12345,
            deleted: false,
            invalid: false,
            no_permissions: false,
            version: Some(WireVector {
                counters: vec![WireCounter { id: 1, value: 2 }],
            }),
            sequence: 1,
            modified_ns: 0,
            modified_by: 0,
            block_size: 0,
            platform: None,
            blocks: vec![WireBlockInfo {
                offset: 0,
                size: 10,
                hash: vec![0xde, 0xad],
            }],
            symlink_target: Vec::new(),
            blocks_hash: Vec::new(),
            encrypted: Vec::new(),
            previous_blocks_hash: Vec::new(),
        }],
        last_sequence: 0,
    };
    let encoded = encode_message(&idx).unwrap();
    let decoded: Index = decode_message(&encoded).unwrap();
    assert_eq!(idx, decoded);
}

#[test]
fn test_file_info_conversion() {
    let original = syncthing_core::types::FileInfo {
        name: "photo.jpg".to_string(),
        file_type: syncthing_core::types::FileType::File,
        size: 2048,
        permissions: 0o644,
        modified_s: 1600000000,
        modified_ns: 0,
        version: syncthing_core::types::Vector::new().with_counter(1, 5),
        sequence: 10,
        block_size: 128,
        blocks: vec![syncthing_core::types::BlockInfo {
            size: 128,
            hash: vec![0xca, 0xfe],
            offset: 0,
        }],
        symlink_target: None,
        deleted: Some(false),
        modified_by: None,
        blocks_hash: None,
        no_permissions: None,
        base_version: None,
    };

    let wire: WireFileInfo = original.clone().into();
    let back: syncthing_core::types::FileInfo = wire.into();

    assert_eq!(back.name, original.name);
    assert_eq!(back.size, original.size);
    assert_eq!(back.modified_s, original.modified_s);
    assert_eq!(back.version, original.version);
    assert_eq!(back.blocks.len(), original.blocks.len());
    assert_eq!(back.blocks[0].hash, original.blocks[0].hash);
    assert_eq!(back.blocks[0].size, original.blocks[0].size);
    assert_eq!(back.deleted, original.deleted);
    assert_eq!(back.sequence, original.sequence);
}

#[test]
fn test_cluster_config_roundtrip() {
    let cc = ClusterConfig {
        folders: vec![WireFolder {
            id: "default".to_string(),
            label: "Default Folder".to_string(),
            r#type: FolderType::SendReceive as i32,
            stop_reason: FolderStopReason::Running as i32,
            devices: vec![WireDevice {
                id: vec![0xab; 32],
                name: "test-device".to_string(),
                addresses: vec!["dynamic".to_string()],
                compression: Compression::Metadata as i32,
                cert_name: String::new(),
                max_sequence: 0,
                introducer: false,
                index_id: 0,
                skip_introduction_removals: false,
                encryption_password_token: Vec::new(),
            }],
        }],
        secondary: false,
    };
    let encoded = encode_message(&cc).unwrap();
    let decoded: ClusterConfig = decode_message(&encoded).unwrap();
    assert_eq!(cc, decoded);
}

#[test]
fn test_ping_roundtrip() {
    let ping = Ping::new(12345);
    let encoded = encode_message(&ping).unwrap();
    let decoded: Ping = decode_message(&encoded).unwrap();
    assert_eq!(decoded.id, 12345);
}

#[test]
fn test_frame_header_roundtrip() {
    for ty in [
        MessageType::ClusterConfig,
        MessageType::Request,
        MessageType::Response,
        MessageType::Ping,
        MessageType::Pong,
        MessageType::Close,
    ] {
        let header = encode_header(ty, BEP_VERSION);
        let (version, decoded) = decode_header(header).unwrap();
        assert_eq!(version, BEP_VERSION);
        assert_eq!(decoded, ty);
    }
}

#[test]
fn test_frame_header_layout() {
    // 默认版本 1 + Ping(6) => byte0=0x10, byte1=0x06
    let header = encode_header(MessageType::Ping, BEP_VERSION);
    assert_eq!(header, [0x10, 0x06]);
}

// ---- K11: 协议版本协商 ----

#[test]
fn test_negotiate_supported_version() {
    // 受支持版本（当前 BEP v1）协商通过，协商结果 = 对端声明版本
    assert!(SUPPORTED_BEP_VERSIONS.contains(&BEP_VERSION));
    assert_eq!(negotiate_protocol_version(BEP_VERSION).unwrap(), BEP_VERSION);
    assert!(check_protocol_version(BEP_VERSION).is_ok());
}

#[test]
fn test_negotiate_unsupported_version_rejected() {
    // 不受支持版本必须返回明确的 protocol 错误，而不是静默放行
    for version in [0u8, 2, 3, 15] {
        let err = negotiate_protocol_version(version)
            .expect_err("unsupported version must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("unsupported BEP protocol version"),
            "error should name the offending version: {}",
            msg
        );
        assert!(check_protocol_version(version).is_err());
    }
}

#[test]
fn test_decode_header_rejects_unsupported_version() {
    // 版本 2 + Ping(6) => byte0=0x20, byte1=0x06：版本 nibble 非法必须拒绝
    let err = decode_header([0x20, 0x06])
        .expect_err("version 2 is unsupported and must not pass silently")
        .to_string();
    assert!(err.contains("unsupported BEP protocol version"), "{}", err);
    // 受支持版本正常解码，返回的 version 即协商结果
    let (version, msg_type) = decode_header(encode_header(MessageType::Ping, BEP_VERSION)).unwrap();
    assert_eq!(version, BEP_VERSION);
    assert_eq!(msg_type, MessageType::Ping);
}

// ---- K10: ClusterConfig 交换语义校验 ----

fn sample_cluster_config() -> ClusterConfig {
    ClusterConfig {
        folders: vec![WireFolder {
            id: "default".to_string(),
            label: "Default Folder".to_string(),
            r#type: FolderType::SendReceive as i32,
            stop_reason: FolderStopReason::Running as i32,
            devices: vec![WireDevice {
                id: vec![0x11; DEVICE_ID_LEN],
                name: "peer".to_string(),
                addresses: vec!["dynamic".to_string()],
                compression: Compression::Metadata as i32,
                cert_name: String::new(),
                max_sequence: 0,
                introducer: false,
                index_id: 0,
                skip_introduction_removals: false,
                encryption_password_token: Vec::new(),
            }],
        }],
        secondary: false,
    }
}

#[test]
fn test_cluster_config_validate_ok() {
    assert!(sample_cluster_config().validate().is_ok());
    // 空配置（无 folder）也是合法的 ClusterConfig
    let empty = ClusterConfig {
        folders: Vec::new(),
        secondary: false,
    };
    assert!(empty.validate().is_ok());
}

#[test]
fn test_cluster_config_validate_rejects_bad_folder_id() {
    let mut cc = sample_cluster_config();
    cc.folders[0].id = String::new();
    let err = cc.validate().unwrap_err().to_string();
    assert!(err.contains("folder id must not be empty"), "{}", err);
}

#[test]
fn test_cluster_config_validate_rejects_duplicate_folder() {
    let mut cc = sample_cluster_config();
    cc.folders.push(cc.folders[0].clone());
    let err = cc.validate().unwrap_err().to_string();
    assert!(err.contains("duplicate folder id"), "{}", err);
}

#[test]
fn test_cluster_config_validate_rejects_bad_device_id() {
    // 缺失/超长 device id（必须 32 字节 SHA-256 DeviceID）
    let mut cc = sample_cluster_config();
    cc.folders[0].devices[0].id = vec![0x11; DEVICE_ID_LEN - 1];
    let err = cc.validate().unwrap_err().to_string();
    assert!(err.contains("device id must be 32 bytes"), "{}", err);
}

#[test]
fn test_cluster_config_validate_rejects_duplicate_device() {
    let mut cc = sample_cluster_config();
    let dup = cc.folders[0].devices[0].clone();
    cc.folders[0].devices.push(dup);
    let err = cc.validate().unwrap_err().to_string();
    assert!(err.contains("duplicate device id"), "{}", err);
}

#[test]
fn test_cluster_config_validate_rejects_unknown_enum_values() {
    let mut cc = sample_cluster_config();
    cc.folders[0].r#type = 99;
    let err = cc.validate().unwrap_err().to_string();
    assert!(err.contains("unknown folder type"), "{}", err);

    let mut cc = sample_cluster_config();
    cc.folders[0].stop_reason = 99;
    let err = cc.validate().unwrap_err().to_string();
    assert!(err.contains("unknown stop reason"), "{}", err);

    let mut cc = sample_cluster_config();
    cc.folders[0].devices[0].compression = 99;
    let err = cc.validate().unwrap_err().to_string();
    assert!(err.contains("unknown device compression"), "{}", err);
}

#[test]
fn test_cluster_config_validate_then_roundtrip() {
    // 交换路径：validate → encode → decode → validate 全链路一致
    let cc = sample_cluster_config();
    cc.validate().unwrap();
    let encoded = encode_message(&cc).unwrap();
    let decoded: ClusterConfig = decode_message(&encoded).unwrap();
    decoded.validate().unwrap();
    assert_eq!(cc, decoded);
}

#[test]
fn test_folder_config_to_wire_folder_conversion() {
    // K10 发送侧桥接：本地文件夹配置 → WireFolder，且产物通过交换校验
    let mut folder = syncthing_core::types::Folder::new("photos", "/data/photos");
    folder.label = Some("Photos".to_string());
    folder.folder_type = syncthing_core::types::FolderType::ReceiveOnly;
    folder.paused = true;
    folder.devices = vec![syncthing_core::DeviceId::from_bytes_array([0x44; DEVICE_ID_LEN])];

    let wire: WireFolder = (&folder).into();
    assert_eq!(wire.id, "photos");
    assert_eq!(wire.label, "Photos");
    assert_eq!(wire.r#type, FolderType::ReceiveOnly as i32);
    assert_eq!(wire.stop_reason, FolderStopReason::Paused as i32);
    assert_eq!(wire.devices.len(), 1);
    assert_eq!(wire.devices[0].id, vec![0x44; DEVICE_ID_LEN]);

    let cc = ClusterConfig {
        folders: vec![wire],
        secondary: false,
    };
    assert!(cc.validate().is_ok());

    // 未暂停 + 无 label 时的缺省映射
    let plain = syncthing_core::types::Folder::new("docs", "/data/docs");
    let wire: WireFolder = (&plain).into();
    assert_eq!(wire.label, "");
    assert_eq!(wire.r#type, FolderType::SendReceive as i32);
    assert_eq!(wire.stop_reason, FolderStopReason::Running as i32);
}
