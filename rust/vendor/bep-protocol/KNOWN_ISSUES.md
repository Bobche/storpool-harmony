# Known Issues - bep-protocol

> ⚠️ **STATUS: UNVERIFIED - Agent-A Delivery**
> 
> This document tracks known issues and limitations in the BEP protocol implementation.
> All code in this crate is preliminary and has NOT been verified against actual Syncthing devices.

## UNVERIFIED Implementation Status

### General Status
- [ ] Code has NOT been tested against real Syncthing devices
- [ ] Protocol compliance has NOT been verified
- [ ] TLS certificate handling needs review
- [ ] Message encoding/decoding needs validation
- [ ] Error handling may be incomplete

### Module Status

#### messages.rs
- **Status**: ⚠️ UNVERIFIED
- **Issues**:
  - Wire format may not match official Syncthing BEP
  - XDR encoding/decoding of Hello messages needs validation
  - protobuf-like encoding is custom, may have compatibility issues
  - Field ordering and types need verification against BEP spec

#### codec.rs
- **Status**: ⚠️ UNVERIFIED
- **Issues**:
  - Custom binary encoding instead of actual protobuf
  - No compression support (LZ4 not implemented)
  - Message framing may not match BEP spec
  - No handling for message pipelining

#### handshake.rs
- **Status**: ⚠️ UNVERIFIED
- **Issues**:
  - Certificate verification is permissive (accepts any cert)
  - Device ID extraction from certificate needs validation
  - TLS configuration may need hardening
  - No support for custom CA certificates
  - Uses `dangerous()` API for client connections

#### connection.rs
- **Status**: ⚠️ UNVERIFIED
- **Issues**:
  - Request/response matching is simplified and may not work correctly
  - No proper handling for concurrent block requests
  - Message routing between sender and receiver needs review
  - Ping/pong keepalive not implemented
  - Connection state management is basic
  - Hello message exchange not integrated

## Missing Features

### Required for BEP v1 Compliance
- [ ] **LZ4 Compression** - Messages should support LZ4 compression
- [x] **Message Pipelining** - Allow multiple in-flight requests — implemented 2027-01-02: connection read/write half-split (`read_half`/`write_half`, `connection.rs:50-52`), shared reader dispatches by message id via `PendingRegistry`; `await_pong`/`await_response` now pure oneshot wait (no racing on bytes); new `take_unconsumed_frame`/`unconsumed_frame_count` for business frames; 3 pipeline tests (`connection.rs`). Commit `5084b98`, merged `d58b036`. Crate tests: 46 passed (27 prior + K7/K10/K11 additions).
- [x] **Proper Request Matching** - Match responses to requests correctly — implemented 2027-01-02: `PendingRegistry` (`connection.rs:81`) maps message id → oneshot waiter; entries are removed on completion, `send_request` timeout, or connection close (`Drop`), preventing mismatched responses and leaks (commit `dd02936`, merged `20b335e`). Unit tests: 27 total in the crate (`messages/tests.rs` 12 + `connection.rs` 8 + `handshake.rs` 7), 27 passed.
- [x] **Ping/Pong Keepalive** - Connection keepalive mechanism — implemented 2027-01-02: inbound Ping auto-replies a same-id Pong (new `MessageType::Pong = 8`); outbound `send_ping(timeout)` / `keepalive()` / `is_keepalive_expired()` (`connection.rs:510/:633/:643`), defaults 10 s response timeout / 30 s interval; new `Ping{id}` payload plus frame helpers `encode_header`/`decode_header` (`messages/mod.rs:410/:419`). Same commit `dd02936` / merge `20b335e`; counted in the 27 passed above.
- [x] **ClusterConfig Handling** - Full cluster config exchange — implemented 2027-01-02: `ClusterConfig::validate`, `send_cluster_config`/`recv_cluster_config`/`exchange_cluster_config` in `handshake.rs`; frame length + version check with `MAX_MESSAGE_SIZE` guard; commit `83b5016`, merged `7d01c63`.
- [x] **Protocol Version Negotiation** - Verify BEP version compatibility — implemented 2027-01-02: `SUPPORTED_BEP_VERSIONS`/`check_protocol_version`/`negotiate_protocol_version` in `messages/mod.rs`; `decode_header` rejects unsupported versions (not silent pass-through); version negotiation tests in `messages/tests.rs`; commit `83b5016`, merged `7d01c63`.
- [x] **Connection State Management** - Hello integration and state tracking — implemented 2027-01-02: shared state between connection and reader task (`ConnectionState`); auto-sets `Disconnected` on broken pipe / rate-limit violation; `is_hello_complete` mirrors `remote_hello`; terminal state fast-fails `send_ping`/`send_request`. Commit `9c3d33c`, merged `b64726b`.

### Performance Optimizations
- [ ] **Zero-copy decoding** - Reduce memory copies
- [ ] **Buffered I/O** - Optimize read/write patterns
- [ ] **Connection pooling** - Reuse connections where possible

### Security Hardening
- [x] **Certificate pinning** - Verify known devices — implemented 2027-01-02: `CertificatePins` (SHA-256 hex fingerprint set, optional opt-in; empty/unset keeps permissive default; matched = pass, unmatched = `Protocol` error with fingerprint). Commit `ec07ef2`, merged `8c5d51b`. 5 tests.
- [x] **Rate limiting** - Prevent DoS attacks — implemented 2027-01-02: `InboundRateLimit` fixed-window, default 2000 frames/s (configurable); exceeding limit returns `Protocol` error, stops reader, drains pending, sets `Disconnected`. Commit `9c3d33c`, merged `b64726b`. 7 tests (included in K12 states).
- [x] **Message size limits** - Enforce stricter limits — `MAX_MESSAGE_SIZE = 500 KiB` (`messages/mod.rs:471`) enforced in both `read_frame` (`connection.rs:211`) and `write_frame` (`connection.rs:187`), plus `send_cluster_config`/`recv_cluster_config` (`handshake.rs:179/:206`); oversized frames rejected with protocol error. Verified 2027-01-02.

## Known Bugs

### None documented yet
- Bugs will be documented here as they are discovered during testing

## Testing Status

### Unit Tests
- [x] Basic encode/decode roundtrip tests
- [x] Hello message tests
- [x] TLS handshake tests
- [x] Integration tests — implemented 2027-01-02: `tests/integration_loopback.rs` (648 lines, 9 `#[tokio::test]` cases) drives the real handshake + frame I/O over local loopback TCP / tokio duplex — Hello exchange, bidirectional Ping/Pong, old/unexpected magic rejection, out-of-order pipeline matching by message id, pipeline timeout isolation, ClusterConfig exchange + validation negatives, K17 inbound rate-limit flood. Commit `81f7c5a`, merged `219e3dc`.
- [x] [wire_compat.rs](tests/wire_compat.rs) — 10 protocol conformance tests (2026-06-03)
- [ ] Compatibility tests with Syncthing (missing)
- [x] **Total**: 58 unit `#[test]`/`#[tokio::test]` (`cargo test -p bep-protocol` 58 passed, 2027-01-02; baseline 27 + K7/K10/K11 +19 + K12/K17 +7 + K16 +5) + 9 integration tests in `tests/integration_loopback.rs` = **67 passed, 0 failed** after merge `219e3dc` (round 12)

### Integration Tests Needed
> Loopback-level integration is covered by `tests/integration_loopback.rs` (9 cases, commit `81f7c5a` / merged `219e3dc`): Hello exchange, bidirectional Ping/Pong, old/unexpected magic rejection, out-of-order pipeline matching by message id, pipeline timeout isolation, ClusterConfig exchange + validation negatives, K17 inbound rate-limit flood. The real-Syncthing interop items below remain open — the loopback peer is a hand-written BEP frame helper, not Syncthing.
1. Connect to real Syncthing instance
2. Perform full index exchange
3. Request and receive blocks
4. Handle concurrent requests
5. Test reconnection scenarios

## Compatibility Notes

### BEP Version
- Target: BEP v1 (as used by Syncthing)
- Implementation: Custom approximation

### TLS Requirements
- Minimum: TLS 1.2
- Client certificates required
- No server certificate verification (BEP design)

## TODO List

### High Priority
1. [x] Implement proper protobuf encoding (use `prost`) — Hello now uses prost::Message derive (2026-06-02)
2. [x] Add LZ4 compression support — write side compression added in syncthing-net connection I/O (2026-06-02)
3. [x] Fix request/response matching — via `PendingRegistry`, see Missing Features (2027-01-02, commit `dd02936` / merge `20b335e`)
4. [ ] Add integration tests with real Syncthing — loopback integration added 2027-01-02 (`tests/integration_loopback.rs`, 9 cases, commit `81f7c5a` / merged `219e3dc`); real-Syncthing interop still open
5. [ ] Verify protocol compliance

### Medium Priority
1. [x] Add message pipelining — read/write half-split + shared reader dispatch, see Missing Features (2027-01-02, commit `5084b98` / merge `d58b036`)
2. [x] Implement keepalive (ping/pong) — `send_ping`/`keepalive`/auto-Pong, see Missing Features (2027-01-02, commit `dd02936` / merge `20b335e`)
3. [ ] Add proper error recovery
4. [ ] Improve logging and diagnostics

### Low Priority
1. [ ] Performance optimizations
2. [ ] Additional metrics
3. [ ] Documentation improvements

## References

- [BEP Protocol Specification](https://docs.syncthing.net/specs/bep-v1.html)
- [Syncthing Documentation](https://docs.syncthing.net/)

## Contact

- **Maintainer**: Agent-A
- **Status**: UNVERIFIED
- **Last Updated**: 2024
