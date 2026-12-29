/// FNV-1a: stable across runs and platforms, unlike std's hasher.
pub fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// As files keep them: in hex, with spaces between them.
pub fn fingerprints(keys: &[u64]) -> String {
    let keys = keys.iter().map(|k| format!("{k:016x}"));
    keys.collect::<Vec<_>>().join(" ")
}

/// None of them when one can't be read.
pub fn parse_fingerprints(text: &str) -> Vec<u64> {
    let keys = text.split_whitespace();
    let keys: Result<_, _> = keys.map(|k| u64::from_str_radix(k, 16)).collect();
    keys.unwrap_or_default()
}

/// How pictures in a page are named.
pub const IMAGE_PREFIX: &str = "img-";

/// Named by content, so the same picture is stored once.
pub fn picture_name(png: &[u8]) -> String {
    format!("{IMAGE_PREFIX}{:016x}.png", fnv1a(png.iter().copied()))
}
