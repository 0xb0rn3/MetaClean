/// ISO BMFF / QuickTime detection and safety checks.
pub fn sniff(bytes: &[u8]) -> bool {
    crate::containers::mp4::is_supported_video(bytes)
}

/// The stream writer preserves byte offsets by replacing removable atoms with
/// same-sized free atoms. Consequently stco and co64 entries need no shifting;
/// edit lists and tkhd rotation matrices are copied without modification.
pub fn offset_preserving_rewrite() -> bool { true }
