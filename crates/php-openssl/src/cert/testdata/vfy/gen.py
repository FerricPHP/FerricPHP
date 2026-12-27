#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
"""Writes the certificates of the X509_verify_cert tests (cert/vfy.rs).

Fixed dates (valid 2000-2099, expired 2000-2001, not yet valid 2090-2099)
keep the expected results stable. Needs python3-cryptography. Run from
this directory: python3 gen.py
"""
import datetime
import os

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

D = datetime.datetime
VALID = (D(2000, 1, 1), D(2099, 12, 31))
EXPIRED = (D(2000, 1, 1), D(2001, 1, 1))
FUTURE = (D(2090, 1, 1), D(2099, 12, 31))

_keys = {}


def key(name):
    """A deterministic-enough P-256 key per name (kept in key-<name>.pem)."""
    if name not in _keys:
        k = ec.derive_private_key(int.from_bytes(name.encode().ljust(16, b"k"), "big"), ec.SECP256R1())
        _keys[name] = k
    return _keys[name]


def name(cn):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, cn)])


def cert(
    out,
    cn,
    issuer_cn,
    k,
    signer,
    serial,
    dates=VALID,
    ca=None,
    pathlen=None,
    ku=None,
    eku=None,
    crit_unknown=False,
    akid_from=None,
    skid=True,
):
    b = (
        x509.CertificateBuilder()
        .subject_name(name(cn))
        .issuer_name(name(issuer_cn))
        .public_key(key(k).public_key())
        .serial_number(serial)
        .not_valid_before(dates[0])
        .not_valid_after(dates[1])
    )
    if ca is not None:
        b = b.add_extension(x509.BasicConstraints(ca=ca, path_length=pathlen), critical=True)
    if ku is not None:
        flags = dict.fromkeys(
            [
                "digital_signature",
                "content_commitment",
                "key_encipherment",
                "data_encipherment",
                "key_agreement",
                "key_cert_sign",
                "crl_sign",
                "encipher_only",
                "decipher_only",
            ],
            False,
        )
        for f in ku:
            flags[f] = True
        b = b.add_extension(x509.KeyUsage(**flags), critical=True)
    if eku is not None:
        b = b.add_extension(x509.ExtendedKeyUsage(eku), critical=False)
    if skid:
        b = b.add_extension(x509.SubjectKeyIdentifier.from_public_key(key(k).public_key()), critical=False)
    if akid_from is not None:
        b = b.add_extension(
            x509.AuthorityKeyIdentifier.from_issuer_public_key(key(akid_from).public_key()),
            critical=False,
        )
    if crit_unknown:
        b = b.add_extension(
            x509.UnrecognizedExtension(x509.ObjectIdentifier("1.2.3.4.5"), b"\x05\x00"),
            critical=True,
        )
    c = b.sign(key(signer), hashes.SHA256())
    with open(out, "ab") as f:
        f.write(c.public_bytes(serialization.Encoding.PEM))


CA_KU = ["key_cert_sign", "crl_sign"]
SERVER = [ExtendedKeyUsageOID.SERVER_AUTH]
EMAIL = [ExtendedKeyUsageOID.EMAIL_PROTECTION]

files = {}


def put(f, *a, **kw):
    files.setdefault(f, 0)
    cert(f, *a, **kw)


for f in os.listdir("."):
    if f.endswith(".pem"):
        os.remove(f)

put("root.pem", "Root", "Root", "root", "root", 1, ca=True, ku=CA_KU, akid_from="root")
put("rootx.pem", "Root", "Root", "root", "root", 2, dates=EXPIRED, ca=True, ku=CA_KU, akid_from="root")
put("inter.pem", "Inter", "Root", "inter", "root", 3, ca=True, ku=CA_KU, akid_from="root")
put("leaf.pem", "leaf.example", "Inter", "leaf", "inter", 4, ku=["digital_signature"], eku=SERVER, akid_from="inter")
put("leaf_root.pem", "leaf-root", "Root", "leaf2", "root", 5, ku=["digital_signature"], eku=SERVER, akid_from="root")
put("leaf_email.pem", "leaf-email", "Root", "leaf3", "root", 6, ku=["digital_signature", "key_encipherment"], eku=EMAIL, akid_from="root")
put("leaf_expired.pem", "leaf-expired", "Root", "leaf4", "root", 7, dates=EXPIRED, akid_from="root")
put("leaf_future.pem", "leaf-future", "Root", "leaf5", "root", 8, dates=FUTURE, akid_from="root")
put("leaf_badsig.pem", "leaf-badsig", "Root", "leaf6", "other", 9, skid=False)
put("leaf_crit.pem", "leaf-crit", "Root", "leaf7", "root", 10, crit_unknown=True, akid_from="root")
put("inter_noca.pem", "Inter NoCA", "Root", "inter2", "root", 11, ca=False, akid_from="root")
put("leaf_noca.pem", "leaf-noca", "Inter NoCA", "leaf8", "inter2", 12, akid_from="inter2")
put("root_pl0.pem", "Root PL0", "Root PL0", "rootpl", "rootpl", 13, ca=True, pathlen=0, ku=CA_KU)
put("inter_pl.pem", "Inter PL", "Root PL0", "inter3", "rootpl", 14, ca=True, ku=CA_KU)
put("leaf_pl.pem", "leaf-pl", "Inter PL", "leaf9", "inter3", 15)
put("inter_noku.pem", "Inter NoKU", "Root", "inter4", "root", 16, ca=True, ku=["digital_signature"], akid_from="root")
put("leaf_noku.pem", "leaf-noku", "Inter NoKU", "leaf10", "inter4", 17)
put("self.pem", "self", "self", "self", "self", 18, ca=False)
put("inter_expired.pem", "Inter", "Root", "inter", "root", 19, dates=EXPIRED, ca=True, ku=CA_KU, akid_from="root")
put("leaf_akid.pem", "leaf-akid", "Root", "leaf11", "root", 20, akid_from="other")
put("other_root.pem", "Other Root", "Other Root", "other", "other", 21, ca=True, ku=CA_KU)
# Two certificates in one file: the expired root first.
put("roots.pem", "Root", "Root", "root", "root", 2, dates=EXPIRED, ca=True, ku=CA_KU, akid_from="root")
put("roots.pem", "Root", "Root", "root", "root", 1, ca=True, ku=CA_KU, akid_from="root")
put("chain.pem", "Inter", "Root", "inter", "root", 3, ca=True, ku=CA_KU, akid_from="root")
put("chain.pem", "Inter PL", "Root PL0", "inter3", "rootpl", 14, ca=True, ku=CA_KU)

print(sorted(files))
