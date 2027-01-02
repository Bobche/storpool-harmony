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
- [ ] **Message Pipelining** - Allow multiple in-flight requests
- [x] **Proper Request Matching** - Match responses to requests correctly — implemented 2027-01-02: `PendingRegistry` (`connection.rs:81`) maps message id → oneshot waiter; entries are removed on completion, `send_request` timeout, or connection close (`Drop`), preventing mismatched responses and leaks (commit `dd02936`, merged `20b335e`). Unit tests: 27 total in the crate (`messages/tests.rs` 12 + `connection.rs` 8 + `handshake.rs` 7), 27 passed.
- [x] **Ping/Pong Keepalive** - Connection keepalive mechanism — implemented 2027-01-02: inbound Ping auto-replies a same-id Pong (new `MessageType::Pong = 8`); outbound `send_ping(timeout)` / `keepalive()` / `is_keepalive_expired()` (`connection.rs:510/:633/:643`), defaults 10 s response timeout / 30 s interval; new `Ping{id}` payload plus frame helpers `encode_header`/`decode_header` (`messages/mod.rs:410/:419`). Same commit `dd02936` / merge `20b335e`; counted in the 27 passed above.
- [ ] **ClusterConfig Handling** - Full cluster config exchange
- [ ] **Protocol Version Negotiation** - Verify BEP version compatibility

### Performance Optimizations
- [ ] **Zero-copy decoding** - Reduce memory copies
- [ ] **Buffered I/O** - Optimize read/write patterns
- [ ] **Connection pooling** - Reuse connections where possible

### Security Hardening
- [ ] **Certificate pinning** - Verify known devices
- [ ] **Rate limiting** - Prevent DoS attacks
- [ ] **Message size limits** - Enforce stricter limits

## Known Bugs

### None documented yet
- Bugs will be documented here as they are discovered during testing

## Testing Status

### Unit Tests
- [x] Basic encode/decode roundtrip tests
- [x] Hello message tests
- [x] TLS handshake tests
- [ ] Integration tests (missing)
- [x] [wire_compat.rs](tests/wire_compat.rs) — 10 protocol conformance tests (2026-06-03)
- [ ] Compatibility tests with Syncthing (missing)

### Integration Tests Needed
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
4. [ ] Add integration tests with real Syncthing
5. [ ] Verify protocol compliance

### Medium Priority
1. [ ] Add message pipelining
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
