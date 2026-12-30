/// Overwrite secret bytes through volatile stores and prevent compiler reordering.
pub fn zeroize(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each pointer is writable, aligned and derived from a live mutable reference.
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

pub struct SecretKey(pub [u8; 32]);
impl Drop for SecretKey {
    fn drop(&mut self) {
        zeroize(&mut self.0);
    }
}

// SHA-256, HMAC, PBKDF2 and ChaCha20-Poly1305 (RFC 8439), std only.
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let [a, b, c, d, e, f, g, hh] = v;
            let t1 = hh
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                .wrapping_add((a & b) ^ (a & c) ^ (b & c));
            v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    inner.extend_from_slice(msg);
    let mut outer: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&sha256(&inner));
    let result = sha256(&outer);
    zeroize(&mut k);
    zeroize(&mut inner);
    zeroize(&mut outer);
    result
}

/// PBKDF2-HMAC-SHA256 with a 32-byte output (one block).
pub fn pbkdf2(password: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    let mut first = salt.to_vec();
    first.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &first);
    let mut out = u;
    for _ in 1..rounds {
        u = hmac_sha256(password, &u);
        for i in 0..32 {
            out[i] ^= u[i];
        }
    }
    zeroize(&mut u);
    out
}

fn le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn chacha_block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut s = [0u32; 16];
    s[..4].copy_from_slice(&[0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]);
    for i in 0..8 {
        s[4 + i] = le(&key[4 * i..]);
    }
    s[12] = counter;
    for i in 0..3 {
        s[13 + i] = le(&nonce[4 * i..]);
    }
    let mut x = s;
    for _ in 0..10 {
        for [a, b, c, d] in [
            [0, 4, 8, 12],
            [1, 5, 9, 13],
            [2, 6, 10, 14],
            [3, 7, 11, 15],
            [0, 5, 10, 15],
            [1, 6, 11, 12],
            [2, 7, 8, 13],
            [3, 4, 9, 14],
        ] {
            x[a] = x[a].wrapping_add(x[b]);
            x[d] = (x[d] ^ x[a]).rotate_left(16);
            x[c] = x[c].wrapping_add(x[d]);
            x[b] = (x[b] ^ x[c]).rotate_left(12);
            x[a] = x[a].wrapping_add(x[b]);
            x[d] = (x[d] ^ x[a]).rotate_left(8);
            x[c] = x[c].wrapping_add(x[d]);
            x[b] = (x[b] ^ x[c]).rotate_left(7);
        }
    }
    let mut out = [0u8; 64];
    for i in 0..16 {
        out[4 * i..4 * i + 4].copy_from_slice(&x[i].wrapping_add(s[i]).to_le_bytes());
    }
    out
}

fn xor_stream(key: &[u8; 32], nonce: &[u8; 12], data: &mut [u8]) {
    for (i, chunk) in data.chunks_mut(64).enumerate() {
        let block = chacha_block(key, i as u32 + 1, nonce);
        for (b, k) in chunk.iter_mut().zip(block) {
            *b ^= k;
        }
    }
}

/// Poly1305 over input already padded to 16-byte blocks (always true for the AEAD).
fn poly1305(key: &[u8], msg: &[u8]) -> [u8; 16] {
    const M: u64 = 0x3ffffff;
    let limbs = |b: &[u8]| -> [u64; 5] {
        let n = u128::from_le_bytes(b[..16].try_into().unwrap_or([0; 16]));
        [0, 26, 52, 78, 104].map(|s| (n >> s) as u64 & M)
    };
    let mut rb = [0u8; 16];
    rb.copy_from_slice(&key[..16]);
    let r = limbs(&(u128::from_le_bytes(rb) & 0x0ffffffc0ffffffc0ffffffc0fffffff).to_le_bytes());
    let mut h = [0u64; 5];
    for block in msg.chunks(16) {
        let n = limbs(block);
        for i in 0..5 {
            h[i] += n[i];
        }
        h[4] += 1 << 24;
        let mut d = [0u64; 5];
        for i in 0..5 {
            for j in 0..5 {
                d[(i + j) % 5] += h[i] * r[j] * if i + j >= 5 { 5 } else { 1 };
            }
        }
        let mut c = 0;
        for i in 0..5 {
            d[i] += c;
            h[i] = d[i] & M;
            c = d[i] >> 26;
        }
        h[0] += c * 5;
        h[1] += h[0] >> 26;
        h[0] &= M;
    }
    for i in 1..4 {
        h[i + 1] += h[i] >> 26;
        h[i] &= M;
    }
    h[0] += (h[4] >> 26) * 5;
    h[4] &= M;
    h[1] += h[0] >> 26;
    h[0] &= M;
    for i in 1..4 {
        h[i + 1] += h[i] >> 26;
        h[i] &= M;
    }
    // Subtract p if h >= p (constant-time select).
    let mut g = [0u64; 5];
    let mut c = 5;
    for i in 0..5 {
        let t = h[i] + c;
        g[i] = t & M;
        c = t >> 26;
    }
    let mask = 0u64.wrapping_sub(c);
    let mut acc: u128 = 0;
    for i in 0..5 {
        acc = acc.wrapping_add((((g[i] & mask) | (h[i] & !mask)) as u128) << (26 * i));
    }
    let mut sb = [0u8; 16];
    sb.copy_from_slice(&key[16..32]);
    acc.wrapping_add(u128::from_le_bytes(sb)).to_le_bytes()
}

fn tag(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ct: &[u8]) -> [u8; 16] {
    let mut m = Vec::new();
    for part in [aad, ct] {
        m.extend_from_slice(part);
        m.resize(m.len().div_ceil(16) * 16, 0);
    }
    m.extend_from_slice(&(aad.len() as u64).to_le_bytes());
    m.extend_from_slice(&(ct.len() as u64).to_le_bytes());
    let mut one_time_key = chacha_block(key, 0, nonce);
    let result = poly1305(&one_time_key[..32], &m);
    zeroize(&mut one_time_key);
    result
}

pub fn seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    let mut out = plain.to_vec();
    xor_stream(key, nonce, &mut out);
    let t = tag(key, nonce, aad, &out);
    out.extend_from_slice(&t);
    out
}

pub fn open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let (ct, t) = sealed.split_at(sealed.len().checked_sub(16)?);
    let expected = tag(key, nonce, aad, ct);
    let mut diff = 0u8;
    for i in 0..16 {
        // Volatile reads prevent an optimizer replacing this fixed-length
        // traversal with an early-exit byte comparison.
        diff |= unsafe { std::ptr::read_volatile(&expected[i]) ^ std::ptr::read_volatile(&t[i]) };
    }
    if diff != 0 {
        return None;
    }
    let mut out = ct.to_vec();
    xor_stream(key, nonce, &mut out);
    Some(out)
}

#[cfg(unix)]
pub fn random_bytes(buf: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(buf)
}

#[cfg(windows)]
pub fn random_bytes(buf: &mut [u8]) -> std::io::Result<()> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(alg: *mut u8, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    // 2 = BCRYPT_USE_SYSTEM_PREFERRED_RNG
    let status =
        unsafe { BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, 2) };
    if status == 0 {
        Ok(())
    } else {
        Err(std::io::Error::other("BCryptGenRandom failed"))
    }
}
