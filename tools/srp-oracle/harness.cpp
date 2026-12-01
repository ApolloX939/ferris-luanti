// Oracle harness: drives Luanti's own srp.cpp with fixed secrets and prints
// the results as known-answer vectors. Lives outside the Ferris Luanti repo.
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>
#include "srp.h"

typedef std::vector<unsigned char> Bytes;

static std::string hex(const unsigned char *p, size_t n) {
	std::string s;
	char b[3];
	for (size_t i = 0; i < n; i++) { snprintf(b, 3, "%02x", p[i]); s += b; }
	return s;
}
static std::string hex(const Bytes &v) { return hex(v.data(), v.size()); }

static Bytes pattern(unsigned char start, size_t n) {
	Bytes v(n);
	for (size_t i = 0; i < n; i++) v[i] = (unsigned char)(start + 7 * i);
	return v;
}

static std::string lower(std::string s) {
	for (auto &c : s) if (c >= 'A' && c <= 'Z') c += 32;
	return s;
}

struct Result {
	Bytes v, A, B, M, K, HAMK;
	bool ok = false;
};

static Result run(const std::string &name, const Bytes &pw, const Bytes &salt,
		const Bytes &a, const Bytes &b) {
	Result r;
	std::string name_l = lower(name);

	// registration side: verifier from the lowercase name
	unsigned char *s = (unsigned char *)malloc(salt.size());
	memcpy(s, salt.data(), salt.size());
	size_t len_s = salt.size();
	unsigned char *v = nullptr; size_t len_v = 0;
	if (srp_create_salted_verification_key(SRP_SHA256, SRP_NG_2048, name_l.c_str(),
			pw.data(), pw.size(), &s, &len_s, &v, &len_v, NULL, NULL) != SRP_OK)
		return r;
	r.v.assign(v, v + len_v);

	// client: A
	SRPUser *usr = srp_user_new(SRP_SHA256, SRP_NG_2048, name.c_str(), name_l.c_str(),
			pw.data(), pw.size(), NULL, NULL);
	char *uname = nullptr; unsigned char *A = nullptr; size_t len_A = 0;
	if (srp_user_start_authentication(usr, &uname, a.data(), a.size(), &A, &len_A) != SRP_OK)
		return r;
	r.A.assign(A, A + len_A);

	// server: B (the server is given the name as the client sent it)
	unsigned char *B = nullptr; size_t len_B = 0;
	SRPVerifier *ver = srp_verifier_new(SRP_SHA256, SRP_NG_2048, name.c_str(), s, len_s,
			v, len_v, A, len_A, b.data(), b.size(), &B, &len_B, NULL, NULL);
	if (!ver || !B) return r;
	r.B.assign(B, B + len_B);

	// client: M
	unsigned char *M = nullptr; size_t len_M = 0;
	srp_user_process_challenge(usr, s, len_s, B, len_B, &M, &len_M);
	if (!M) return r;
	r.M.assign(M, M + len_M);
	size_t klen = 0;
	const unsigned char *K = srp_user_get_session_key(usr, &klen);
	r.K.assign(K, K + klen);

	// server verifies M and answers with HAMK
	unsigned char *HAMK = nullptr;
	srp_verifier_verify_session(ver, M, &HAMK);
	if (!HAMK) return r;
	r.HAMK.assign(HAMK, HAMK + 32);
	srp_user_verify_session(usr, HAMK);
	r.ok = srp_user_is_authenticated(usr) && srp_verifier_is_authenticated(ver);
	return r;
}

static void print(const char *label, const std::string &name, const Bytes &pw,
		const Bytes &salt, const Bytes &a, const Bytes &b, const Result &r) {
	printf("CASE %s\n", label);
	printf("  name=%s\n  password_hex=%s\n  salt=%s\n  a=%s\n  b=%s\n", name.c_str(),
			hex(pw).c_str(), hex(salt).c_str(), hex(a).c_str(), hex(b).c_str());
	printf("  ok=%d\n  v=%s\n  A=%s\n  B=%s\n  M=%s\n  K=%s\n  HAMK=%s\n", (int)r.ok,
			hex(r.v).c_str(), hex(r.A).c_str(), hex(r.B).c_str(), hex(r.M).c_str(),
			hex(r.K).c_str(), hex(r.HAMK).c_str());
}

int main() {
	Bytes salt = pattern(0x00, 16);
	Bytes a = pattern(0x11, 32);
	Bytes b = pattern(0x80, 32);

	auto pw = [](const char *s) { return Bytes(s, s + strlen(s)); };

	{ // mixed-case name: x uses the lowercase name, M uses the original
		Result r = run("Alice", pw("password123"), salt, a, b);
		print("mixed_case_name", "Alice", pw("password123"), salt, a, b, r);
	}
	{ // empty password
		Result r = run("bob", pw(""), salt, a, b);
		print("empty_password", "bob", pw(""), salt, a, b, r);
	}
	{ // legacy-style password string (base64 text)
		const char *legacy = "8x3Qm2n7Zq1rYwPpL0cK5s9vB4E=";
		Result r = run("Carol_X", pw(legacy), salt, a, b);
		print("legacy_style_password", "Carol_X", pw(legacy), salt, a, b, r);
	}
	{ // search for an `a` whose A is shorter than 256 bytes (leading zero byte)
		for (unsigned i = 0; i < 200000; i++) {
			Bytes aa = pattern((unsigned char)(i & 0xff), 32);
			aa[0] = (unsigned char)(i >> 8);
			aa[1] = (unsigned char)(i >> 16);
			Result r = run("dave", pw("pw"), salt, aa, b);
			if (r.ok && r.A.size() < 256) {
				print("short_A", "dave", pw("pw"), salt, aa, b, r);
				break;
			}
		}
	}
	{ // search for a `b` whose B is shorter than 256 bytes
		for (unsigned i = 0; i < 200000; i++) {
			Bytes bb = pattern((unsigned char)(i & 0xff), 32);
			bb[0] = (unsigned char)(i >> 8);
			bb[1] = (unsigned char)(i >> 16);
			Result r = run("erin", pw("pw"), salt, a, bb);
			if (r.ok && r.B.size() < 256) {
				print("short_B", "erin", pw("pw"), salt, a, bb, r);
				break;
			}
		}
	}
	return 0;
}
