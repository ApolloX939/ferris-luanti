//! SRP login as Luanti 5.18.0 implements it.
//!
//! Luanti uses a variant of SRP-6a (Tom Cocagne's `csrp`) over the 2048-bit
//! RFC 5054 group with SHA-256. This module follows `src/util/srp.cpp`,
//! `src/util/auth.cpp` and `Client::startAuth` from that release. Its output
//! is checked against known-answer vectors produced by compiling Luanti's own
//! `srp.cpp` (see `srp/vectors.rs`).
//!
//! Details that are easy to get wrong, all taken from the source:
//!
//! - `x = H(salt | H(lowercase(name) ":" password))`, but the proof `M` uses
//!   the name **as the player typed it**.
//! - `k` and `u` hash their inputs left-padded to the byte length of `N`;
//!   `K`, `M` and the proof use minimal big-endian bytes with no padding.
//! - On the wire `A`, `B` and the verifier are minimal big-endian bytes.
//! - The legacy password is `base64(sha1(name + password))` using the
//!   standard alphabet **without `=` padding**, and is empty if the password
//!   is.
//!
//! Timing: big-integer arithmetic here is not constant time, like Luanti's
//! own GMP use. That is acceptable for a game login but is not a general
//! purpose SRP implementation.

use std::fmt;
use std::sync::OnceLock;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use ferris_luanti_proto::message::{LoginBase, ToServer};
use num_bigint::BigUint;
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::session::{AuthError, AuthProvider, Mechanism};

mod group;
#[cfg(test)]
mod vectors;

/// Length in bytes of a SHA-256 digest.
pub const HASH_LEN: usize = 32;

/// Length in bytes of the random client secret `a` (`mpz_fill_random`).
pub const SECRET_LEN: usize = 32;

/// Length in bytes of a freshly generated salt (`srp_create_salted_verification_key`).
pub const SALT_LEN: usize = 16;

/// Why an SRP step failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SrpError {
    /// The server's public value `B` was unusable: zero, a multiple of `N`,
    /// longer than `N`, or it made `u` or the shared secret zero. Luanti's
    /// client reports these as an "SRP-6a S_B safety check violation".
    UnsafeServerValue,
}

impl fmt::Display for SrpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafeServerValue => {
                write!(f, "SRP-6a safety check failed on the server's value")
            }
        }
    }
}

impl std::error::Error for SrpError {}

struct Group {
    n: BigUint,
    g: BigUint,
    /// Byte length of `N`, the padding width for `k` and `u`.
    n_len: usize,
    k: BigUint,
    /// `H(N) xor H(g)` over minimal bytes, used in every proof.
    h_xor: [u8; HASH_LEN],
}

fn group() -> &'static Group {
    static GROUP: OnceLock<Group> = OnceLock::new();
    GROUP.get_or_init(|| {
        // A parse failure here would be a build-time data error, caught by
        // `group_is_a_2048_bit_safe_prime`.
        let n = BigUint::parse_bytes(group::N_HEX.as_bytes(), 16).unwrap_or_default();
        let g = BigUint::from(group::G);
        let n_len = bytes_len(&n);
        let k = from_hash(&hash(&[
            &pad(&n, n_len).unwrap_or_default(),
            &pad(&g, n_len).unwrap_or_default(),
        ]));
        let h_n = hash(&[&n.to_bytes_be()]);
        let h_g = hash(&[&g.to_bytes_be()]);
        let mut h_xor = [0u8; HASH_LEN];
        for (out, (a, b)) in h_xor.iter_mut().zip(h_n.iter().zip(h_g.iter())) {
            *out = a ^ b;
        }
        Group {
            n,
            g,
            n_len,
            k,
            h_xor,
        }
    })
}

fn hash(parts: &[&[u8]]) -> [u8; HASH_LEN] {
    let mut h = Sha256::new();
    for part in parts {
        h.update(part);
    }
    h.finalize().into()
}

fn from_hash(digest: &[u8; HASH_LEN]) -> BigUint {
    BigUint::from_bytes_be(digest)
}

/// Minimal big-endian byte length (`mpz_num_bytes`).
fn bytes_len(n: &BigUint) -> usize {
    usize::try_from(n.bits().div_ceil(8)).unwrap_or(usize::MAX)
}

/// `n` as big-endian bytes left-padded with zeros to `len`, or `None` if it
/// does not fit (Luanti's `H_nn` fails in that case).
fn pad(n: &BigUint, len: usize) -> Option<Vec<u8>> {
    let bytes = n.to_bytes_be();
    let pad_len = len.checked_sub(bytes.len())?;
    let mut out = vec![0u8; pad_len];
    out.extend_from_slice(&bytes);
    Some(out)
}

/// `x = H(salt | H(name ":" password))`; `name` must already be lowercase.
fn calculate_x(salt: &[u8], name_lower: &[u8], password: &[u8]) -> BigUint {
    let inner = hash(&[name_lower, b":", password]);
    from_hash(&hash(&[salt, &inner]))
}

fn lowercase(name: &str) -> Vec<u8> {
    name.as_bytes().to_ascii_lowercase()
}

/// The password Luanti sends for `AUTH_MECHANISM_LEGACY_PASSWORD`
/// (`translate_password` in `auth.cpp`): empty for an empty password,
/// otherwise `base64(sha1(name + password))` without padding.
pub fn legacy_password(name: &str, password: &[u8]) -> Vec<u8> {
    if password.is_empty() {
        return Vec::new();
    }
    let mut h = Sha1::new();
    h.update(name.as_bytes());
    h.update(password);
    STANDARD_NO_PAD.encode(h.finalize()).into_bytes()
}

/// Computes the verifier a server stores for first-login registration
/// (`TOSERVER_FIRST_SRP`): `g^x mod N` as minimal big-endian bytes, with `x`
/// built from the lowercase `name`.
pub fn create_verifier(name: &str, password: &[u8], salt: &[u8]) -> Vec<u8> {
    let grp = group();
    let x = calculate_x(salt, &lowercase(name), password);
    grp.g.modpow(&x, &grp.n).to_bytes_be()
}

/// The client's proof and keys after processing the server's challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    /// `M`, sent to the server in `TOSERVER_SRP_BYTES_M`.
    pub m: [u8; HASH_LEN],
    /// The session key `K = H(S)`.
    pub session_key: [u8; HASH_LEN],
    /// `H(A | M | K)`, the proof a server could send back. Luanti's server
    /// computes it but never sends it, so this is for local checks.
    pub server_proof: [u8; HASH_LEN],
}

/// The client side of one SRP login attempt.
#[derive(Debug, Clone)]
pub struct Client {
    name: String,
    name_lower: Vec<u8>,
    password: Vec<u8>,
    a: BigUint,
    big_a: BigUint,
}

impl Client {
    /// Starts a login as `name` with `password`, using `secret_a` (normally
    /// [`SECRET_LEN`] random bytes) as the private value `a`.
    pub fn new(name: &str, password: &[u8], secret_a: &[u8]) -> Self {
        let grp = group();
        let a = BigUint::from_bytes_be(secret_a);
        let big_a = grp.g.modpow(&a, &grp.n);
        Self {
            name: name.to_string(),
            name_lower: lowercase(name),
            password: password.to_vec(),
            a,
            big_a,
        }
    }

    /// `A = g^a mod N` as minimal big-endian bytes, for `TOSERVER_SRP_BYTES_A`.
    pub fn public_value(&self) -> Vec<u8> {
        self.big_a.to_bytes_be()
    }

    /// Answers the server's `salt` and public value `B`.
    ///
    /// Rejects the values Luanti's client rejects (`B == 0`, `u == 0`, `B`
    /// longer than `N`) and, more strictly, `B` that is a multiple of `N` and
    /// a zero shared secret, which a legitimate server never sends.
    pub fn process_challenge(&self, salt: &[u8], bytes_b: &[u8]) -> Result<Proof, SrpError> {
        let grp = group();
        let big_b = BigUint::from_bytes_be(bytes_b);
        if big_b.bits() == 0 || &big_b % &grp.n == BigUint::ZERO {
            return Err(SrpError::UnsafeServerValue);
        }

        let padded_a = pad(&self.big_a, grp.n_len).ok_or(SrpError::UnsafeServerValue)?;
        let padded_b = pad(&big_b, grp.n_len).ok_or(SrpError::UnsafeServerValue)?;
        let u = from_hash(&hash(&[&padded_a, &padded_b]));
        if u.bits() == 0 {
            return Err(SrpError::UnsafeServerValue);
        }

        let x = calculate_x(salt, &self.name_lower, &self.password);

        // S = (B - k*g^x) ^ (a + u*x) mod N
        let kgx = (&grp.k * grp.g.modpow(&x, &grp.n)) % &grp.n;
        let base = (&big_b + &grp.n - kgx) % &grp.n;
        let exponent = &self.a + &u * &x;
        let shared = base.modpow(&exponent, &grp.n);
        if shared.bits() == 0 {
            return Err(SrpError::UnsafeServerValue);
        }

        let session_key = hash(&[&shared.to_bytes_be()]);
        let big_a_bytes = self.big_a.to_bytes_be();
        let m = hash(&[
            &grp.h_xor,
            &hash(&[self.name.as_bytes()]),
            salt,
            &big_a_bytes,
            &big_b.to_bytes_be(),
            &session_key,
        ]);
        let server_proof = hash(&[&big_a_bytes, &m, &session_key]);
        Ok(Proof {
            m,
            session_key,
            server_proof,
        })
    }
}

type Entropy = Box<dyn FnMut(&mut [u8]) -> Result<(), AuthError> + Send>;

fn os_entropy(buf: &mut [u8]) -> Result<(), AuthError> {
    getrandom::fill(buf).map_err(|e| AuthError(format!("no secure random numbers: {e}")))
}

/// An [`AuthProvider`] that logs in (or registers) with a password using the
/// SRP exchange above.
pub struct SrpLogin {
    password: Vec<u8>,
    entropy: Entropy,
    client: Option<Client>,
}

impl fmt::Debug for SrpLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // never print the password
        f.debug_struct("SrpLogin").finish_non_exhaustive()
    }
}

impl SrpLogin {
    /// Uses the operating system's random number generator.
    pub fn new(password: impl Into<Vec<u8>>) -> Self {
        Self::with_entropy(password, os_entropy)
    }

    /// Uses `entropy` to fill the secret `a` and the registration salt.
    /// Intended for tests that need reproducible values.
    pub fn with_entropy(
        password: impl Into<Vec<u8>>,
        entropy: impl FnMut(&mut [u8]) -> Result<(), AuthError> + Send + 'static,
    ) -> Self {
        Self {
            password: password.into(),
            entropy: Box::new(entropy),
            client: None,
        }
    }
}

impl AuthProvider for SrpLogin {
    fn start(&mut self, mechanism: Mechanism, player_name: &str) -> Result<ToServer, AuthError> {
        match mechanism {
            Mechanism::FirstSrp => {
                let mut salt = [0u8; SALT_LEN];
                (self.entropy)(&mut salt)?;
                Ok(ToServer::FirstSrp {
                    verifier: create_verifier(player_name, &self.password, &salt),
                    salt: salt.to_vec(),
                    is_empty: self.password.is_empty(),
                })
            }
            Mechanism::Srp | Mechanism::LegacyPassword => {
                let (password, based_on) = if mechanism == Mechanism::LegacyPassword {
                    (
                        legacy_password(player_name, &self.password),
                        LoginBase::LegacyHash,
                    )
                } else {
                    (self.password.clone(), LoginBase::Password)
                };
                let mut secret = [0u8; SECRET_LEN];
                (self.entropy)(&mut secret)?;
                let client = Client::new(player_name, &password, &secret);
                let bytes_a = client.public_value();
                self.client = Some(client);
                Ok(ToServer::SrpBytesA { bytes_a, based_on })
            }
        }
    }

    fn challenge(&mut self, salt: &[u8], bytes_b: &[u8]) -> Result<ToServer, AuthError> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| AuthError("challenge before start".into()))?;
        let proof = client
            .process_challenge(salt, bytes_b)
            .map_err(|e| AuthError(e.to_string()))?;
        Ok(ToServer::SrpBytesM {
            bytes_m: proof.m.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::vectors::{VECTORS, Vector};
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        assert_eq!(s.len() % 2, 0);
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Fermat test to base `base`: `base^(n-1) == 1 mod n`.
    fn fermat(n: &BigUint, base: u32) -> bool {
        let one = BigUint::from(1u8);
        BigUint::from(base).modpow(&(n - &one), n) == one
    }

    #[test]
    fn group_is_a_2048_bit_safe_prime() {
        let grp = group();
        assert_eq!(grp.n.bits(), 2048);
        assert_eq!(grp.n_len, 256);
        let one = BigUint::from(1u8);
        let q = (&grp.n - &one) >> 1;
        // N and (N - 1) / 2 are both probable primes: a single wrong digit
        // makes these fail with overwhelming probability.
        for base in [2, 3, 5, 7, 11] {
            assert!(fermat(&grp.n, base), "N fails base {base}");
            assert!(fermat(&q, base), "(N-1)/2 fails base {base}");
        }
        assert_eq!(grp.g, BigUint::from(2u8));
    }

    #[test]
    fn matches_every_known_answer_vector_from_the_luanti_oracle() {
        assert!(VECTORS.len() >= 5);
        for v in VECTORS {
            let password = unhex(v.password_hex);
            let salt = unhex(v.salt);

            assert_eq!(
                hex(&create_verifier(v.name, &password, &salt)),
                v.v,
                "{}: verifier",
                v.label
            );

            let client = Client::new(v.name, &password, &unhex(v.a));
            assert_eq!(hex(&client.public_value()), v.big_a, "{}: A", v.label);

            let proof = client
                .process_challenge(&salt, &unhex(v.big_b))
                .unwrap_or_else(|e| panic!("{}: {e}", v.label));
            assert_eq!(hex(&proof.m), v.m, "{}: M", v.label);
            assert_eq!(hex(&proof.session_key), v.k, "{}: K", v.label);
            assert_eq!(hex(&proof.server_proof), v.hamk, "{}: HAMK", v.label);
        }
    }

    #[test]
    fn server_public_value_follows_from_k_v_and_b() {
        // B = k*v + g^b mod N, rebuilt from our own k and the oracle's v, b
        let grp = group();
        for v in VECTORS {
            let verifier = BigUint::from_bytes_be(&unhex(v.v));
            let b = BigUint::from_bytes_be(&unhex(v.b));
            let big_b = (&grp.k * verifier + grp.g.modpow(&b, &grp.n)) % &grp.n;
            assert_eq!(hex(&big_b.to_bytes_be()), v.big_b, "{}: B", v.label);
        }
    }

    #[test]
    fn vectors_cover_the_tricky_cases() {
        let find = |label: &str| -> &Vector {
            VECTORS
                .iter()
                .find(|v| v.label == label)
                .unwrap_or_else(|| panic!("missing vector {label}"))
        };
        // mixed-case name: x uses lowercase, M uses the original
        assert_ne!(
            find("mixed_case_name").name,
            find("mixed_case_name").name.to_ascii_lowercase()
        );
        // empty password
        assert_eq!(find("empty_password").password_hex, "");
        // values with a leading zero byte are 255 bytes, not 256
        assert_eq!(find("short_A").big_a.len(), 255 * 2);
        assert_eq!(find("short_B").big_b.len(), 255 * 2);
    }

    #[test]
    fn name_case_matters_for_the_proof_but_not_for_x() {
        let password = b"pw".to_vec();
        let salt = unhex("00070e151c232a31383f464d545b6269");
        let a = unhex("11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dce3ea");
        // the verifier ignores case...
        assert_eq!(
            create_verifier("Alice", &password, &salt),
            create_verifier("alice", &password, &salt)
        );
        // ...but the proof does not
        let v = VECTORS
            .iter()
            .find(|v| v.label == "mixed_case_name")
            .unwrap();
        let b = unhex(v.big_b);
        let upper = Client::new("Alice", b"password123", &a)
            .process_challenge(&unhex(v.salt), &b)
            .unwrap();
        let lower = Client::new("alice", b"password123", &a)
            .process_challenge(&unhex(v.salt), &b)
            .unwrap();
        assert_ne!(upper.m, lower.m);
        assert_eq!(upper.session_key, lower.session_key);
    }

    #[test]
    fn rejects_unsafe_server_values() {
        let client = Client::new("alice", b"pw", &[7u8; SECRET_LEN]);
        let salt = [1u8; SALT_LEN];
        let n = group().n.clone();

        // B = 0, and the empty encoding of zero
        assert_eq!(
            client.process_challenge(&salt, &[0]),
            Err(SrpError::UnsafeServerValue)
        );
        assert_eq!(
            client.process_challenge(&salt, &[]),
            Err(SrpError::UnsafeServerValue)
        );
        // B = N and B = 2N: multiples of N
        assert_eq!(
            client.process_challenge(&salt, &n.to_bytes_be()),
            Err(SrpError::UnsafeServerValue)
        );
        assert_eq!(
            client.process_challenge(&salt, &(&n * 2u8).to_bytes_be()),
            Err(SrpError::UnsafeServerValue)
        );
        // B longer than N
        assert_eq!(
            client.process_challenge(&salt, &[0xff; 257]),
            Err(SrpError::UnsafeServerValue)
        );
        // an ordinary value is accepted
        assert!(client.process_challenge(&salt, &[5]).is_ok());
    }

    #[test]
    fn leading_zero_bytes_in_b_do_not_change_the_result() {
        let v = &VECTORS[0];
        let client = Client::new(v.name, &unhex(v.password_hex), &unhex(v.a));
        let b = unhex(v.big_b);
        let mut padded = vec![0, 0];
        padded.extend_from_slice(&b);
        assert_eq!(
            client.process_challenge(&unhex(v.salt), &b),
            client.process_challenge(&unhex(v.salt), &padded)
        );
    }

    #[test]
    fn legacy_password_is_unpadded_base64_of_sha1() {
        assert_eq!(legacy_password("alice", b""), b"");
        let got = legacy_password("alice", b"secret");
        assert_eq!(got.len(), 27, "20 bytes encode to 27 characters unpadded");
        assert!(!got.contains(&b'='));
        assert!(
            got.iter()
                .all(|c| c.is_ascii_alphanumeric() || *c == b'+' || *c == b'/')
        );
        // the name is used as given, not lowercased
        assert_ne!(
            legacy_password("Alice", b"secret"),
            legacy_password("alice", b"secret")
        );
    }

    #[test]
    fn legacy_password_known_digest() {
        // SHA-1("abc") = a9993e364706816aba3e25717850c26c9cd0d89d, so with an
        // empty name the legacy password is its base64 without padding.
        assert_eq!(legacy_password("", b"abc"), b"qZk+NkcGgWq6PiVxeFDCbJzQ2J0");
    }

    /// Entropy that yields the same pattern as the oracle harness: the byte
    /// at index i is `start + 7*i`.
    fn pattern_entropy(start: u8) -> impl FnMut(&mut [u8]) -> Result<(), AuthError> + Send {
        move |buf: &mut [u8]| {
            for (i, b) in buf.iter_mut().enumerate() {
                *b = start.wrapping_add(7u8.wrapping_mul(i as u8));
            }
            Ok(())
        }
    }

    #[test]
    fn login_provider_reproduces_a_vector_end_to_end() {
        let v = &VECTORS[0]; // mixed_case_name, a = pattern(0x11)
        let mut login = SrpLogin::with_entropy(unhex(v.password_hex), pattern_entropy(0x11));
        let first = login.start(Mechanism::Srp, v.name).unwrap();
        assert_eq!(
            first,
            ToServer::SrpBytesA {
                bytes_a: unhex(v.big_a),
                based_on: LoginBase::Password
            }
        );
        let second = login.challenge(&unhex(v.salt), &unhex(v.big_b)).unwrap();
        assert_eq!(
            second,
            ToServer::SrpBytesM {
                bytes_m: unhex(v.m)
            }
        );
    }

    #[test]
    fn login_provider_registers_with_a_verifier() {
        let v = &VECTORS[0]; // salt = pattern(0x00)
        let mut login = SrpLogin::with_entropy(unhex(v.password_hex), pattern_entropy(0x00));
        assert_eq!(
            login.start(Mechanism::FirstSrp, v.name).unwrap(),
            ToServer::FirstSrp {
                salt: unhex(v.salt),
                verifier: unhex(v.v),
                is_empty: false
            }
        );
        let mut empty = SrpLogin::with_entropy(Vec::new(), pattern_entropy(0x00));
        assert!(matches!(
            empty.start(Mechanism::FirstSrp, "bob").unwrap(),
            ToServer::FirstSrp { is_empty: true, .. }
        ));
    }

    #[test]
    fn legacy_login_hashes_the_password_and_reports_the_base() {
        let mut login = SrpLogin::with_entropy(b"secret".to_vec(), pattern_entropy(0x11));
        let started = login.start(Mechanism::LegacyPassword, "Alice").unwrap();
        let ToServer::SrpBytesA { bytes_a, based_on } = started else {
            panic!("expected SrpBytesA");
        };
        assert_eq!(based_on, LoginBase::LegacyHash);
        let expected = Client::new("Alice", &legacy_password("Alice", b"secret"), &{
            let mut a = [0u8; SECRET_LEN];
            pattern_entropy(0x11)(&mut a).unwrap();
            a
        });
        assert_eq!(bytes_a, expected.public_value());
    }

    #[test]
    fn challenge_before_start_and_entropy_failure_are_errors() {
        let mut login = SrpLogin::with_entropy(b"pw".to_vec(), pattern_entropy(0));
        assert!(login.challenge(&[1], &[2]).is_err());

        let mut broken = SrpLogin::with_entropy(b"pw".to_vec(), |_: &mut [u8]| {
            Err(AuthError("no entropy".into()))
        });
        assert!(broken.start(Mechanism::Srp, "alice").is_err());
        assert!(broken.start(Mechanism::FirstSrp, "alice").is_err());
    }

    #[test]
    fn unsafe_challenge_surfaces_as_an_auth_error() {
        let mut login = SrpLogin::with_entropy(b"pw".to_vec(), pattern_entropy(3));
        login.start(Mechanism::Srp, "alice").unwrap();
        assert!(login.challenge(&[1; 16], &[0]).is_err());
    }

    #[test]
    fn os_entropy_works_and_is_not_constant() {
        let mut a = [0u8; SECRET_LEN];
        let mut b = [0u8; SECRET_LEN];
        os_entropy(&mut a).unwrap();
        os_entropy(&mut b).unwrap();
        assert_ne!(a, b);
        assert_ne!(a, [0u8; SECRET_LEN]);
    }

    #[test]
    fn debug_output_never_contains_the_password() {
        let login = SrpLogin::with_entropy(b"hunter2".to_vec(), pattern_entropy(0));
        assert!(!format!("{login:?}").contains("hunter2"));
    }
}
