// Derived from OpenSSL 3.0.13 crypto/objects/obj_dat.c, the generated
// crypto/objects/obj_dat.h, and crypto/asn1/a_object.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! libcrypto's built-in object table: `OBJ_nid2sn`, `OBJ_nid2ln`,
//! `OBJ_sn2nid`, `OBJ_ln2nid`, `OBJ_obj2nid` and the dotted form of
//! `OBJ_obj2txt`. Generated from `obj_dat.h`; the three index arrays keep C's
//! orders (`sn_cmp`, `ln_cmp`, `obj_cmp`) for binary search. The objects
//! `OBJ_create` adds (`obj_dat.c`'s `added` table) are found too.
//! [`txt2obj`] is `OBJ_txt2obj` with `a2d_ASN1_OBJECT`, raising the errors
//! libcrypto raises.

use std::cmp::Ordering;
use std::fmt::Write as _;

/// `nid_objs`: short name, long name and OID contents, indexed by NID.
/// Retired NIDs have no names.
pub(crate) static OBJS: &[(Option<&str>, Option<&str>, &[u8])] = &[
    (Some("UNDEF"), Some("undefined"), &[]),
    (
        Some("rsadsi"),
        Some("RSA Data Security, Inc."),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D],
    ),
    (
        Some("pkcs"),
        Some("RSA Data Security, Inc. PKCS"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01],
    ),
    (
        Some("MD2"),
        Some("md2"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x02],
    ),
    (
        Some("MD5"),
        Some("md5"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x05],
    ),
    (
        Some("RC4"),
        Some("rc4"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x04],
    ),
    (
        Some("rsaEncryption"),
        Some("rsaEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01],
    ),
    (
        Some("RSA-MD2"),
        Some("md2WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x02],
    ),
    (
        Some("RSA-MD5"),
        Some("md5WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x04],
    ),
    (
        Some("PBE-MD2-DES"),
        Some("pbeWithMD2AndDES-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x01],
    ),
    (
        Some("PBE-MD5-DES"),
        Some("pbeWithMD5AndDES-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x03],
    ),
    (Some("X500"), Some("directory services (X.500)"), &[0x55]),
    (Some("X509"), Some("X509"), &[0x55, 0x04]),
    (Some("CN"), Some("commonName"), &[0x55, 0x04, 0x03]),
    (Some("C"), Some("countryName"), &[0x55, 0x04, 0x06]),
    (Some("L"), Some("localityName"), &[0x55, 0x04, 0x07]),
    (Some("ST"), Some("stateOrProvinceName"), &[0x55, 0x04, 0x08]),
    (Some("O"), Some("organizationName"), &[0x55, 0x04, 0x0A]),
    (
        Some("OU"),
        Some("organizationalUnitName"),
        &[0x55, 0x04, 0x0B],
    ),
    (Some("RSA"), Some("rsa"), &[0x55, 0x08, 0x01, 0x01]),
    (
        Some("pkcs7"),
        Some("pkcs7"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07],
    ),
    (
        Some("pkcs7-data"),
        Some("pkcs7-data"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01],
    ),
    (
        Some("pkcs7-signedData"),
        Some("pkcs7-signedData"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02],
    ),
    (
        Some("pkcs7-envelopedData"),
        Some("pkcs7-envelopedData"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x03],
    ),
    (
        Some("pkcs7-signedAndEnvelopedData"),
        Some("pkcs7-signedAndEnvelopedData"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x04],
    ),
    (
        Some("pkcs7-digestData"),
        Some("pkcs7-digestData"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x05],
    ),
    (
        Some("pkcs7-encryptedData"),
        Some("pkcs7-encryptedData"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x06],
    ),
    (
        Some("pkcs3"),
        Some("pkcs3"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x03],
    ),
    (
        Some("dhKeyAgreement"),
        Some("dhKeyAgreement"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x03, 0x01],
    ),
    (
        Some("DES-ECB"),
        Some("des-ecb"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x06],
    ),
    (
        Some("DES-CFB"),
        Some("des-cfb"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x09],
    ),
    (
        Some("DES-CBC"),
        Some("des-cbc"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x07],
    ),
    (
        Some("DES-EDE"),
        Some("des-ede"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x11],
    ),
    (Some("DES-EDE3"), Some("des-ede3"), &[]),
    (
        Some("IDEA-CBC"),
        Some("idea-cbc"),
        &[
            0x2B, 0x06, 0x01, 0x04, 0x01, 0x81, 0x3C, 0x07, 0x01, 0x01, 0x02,
        ],
    ),
    (Some("IDEA-CFB"), Some("idea-cfb"), &[]),
    (Some("IDEA-ECB"), Some("idea-ecb"), &[]),
    (
        Some("RC2-CBC"),
        Some("rc2-cbc"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x02],
    ),
    (Some("RC2-ECB"), Some("rc2-ecb"), &[]),
    (Some("RC2-CFB"), Some("rc2-cfb"), &[]),
    (Some("RC2-OFB"), Some("rc2-ofb"), &[]),
    (Some("SHA"), Some("sha"), &[0x2B, 0x0E, 0x03, 0x02, 0x12]),
    (
        Some("RSA-SHA"),
        Some("shaWithRSAEncryption"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x0F],
    ),
    (Some("DES-EDE-CBC"), Some("des-ede-cbc"), &[]),
    (
        Some("DES-EDE3-CBC"),
        Some("des-ede3-cbc"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x07],
    ),
    (
        Some("DES-OFB"),
        Some("des-ofb"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x08],
    ),
    (Some("IDEA-OFB"), Some("idea-ofb"), &[]),
    (
        Some("pkcs9"),
        Some("pkcs9"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09],
    ),
    (
        Some("emailAddress"),
        Some("emailAddress"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x01],
    ),
    (
        Some("unstructuredName"),
        Some("unstructuredName"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x02],
    ),
    (
        Some("contentType"),
        Some("contentType"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x03],
    ),
    (
        Some("messageDigest"),
        Some("messageDigest"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x04],
    ),
    (
        Some("signingTime"),
        Some("signingTime"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x05],
    ),
    (
        Some("countersignature"),
        Some("countersignature"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x06],
    ),
    (
        Some("challengePassword"),
        Some("challengePassword"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x07],
    ),
    (
        Some("unstructuredAddress"),
        Some("unstructuredAddress"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x08],
    ),
    (
        Some("extendedCertificateAttributes"),
        Some("extendedCertificateAttributes"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x09],
    ),
    (
        Some("Netscape"),
        Some("Netscape Communications Corp."),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42],
    ),
    (
        Some("nsCertExt"),
        Some("Netscape Certificate Extension"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01],
    ),
    (
        Some("nsDataType"),
        Some("Netscape Data Type"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x02],
    ),
    (Some("DES-EDE-CFB"), Some("des-ede-cfb"), &[]),
    (Some("DES-EDE3-CFB"), Some("des-ede3-cfb"), &[]),
    (Some("DES-EDE-OFB"), Some("des-ede-ofb"), &[]),
    (Some("DES-EDE3-OFB"), Some("des-ede3-ofb"), &[]),
    (Some("SHA1"), Some("sha1"), &[0x2B, 0x0E, 0x03, 0x02, 0x1A]),
    (
        Some("RSA-SHA1"),
        Some("sha1WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x05],
    ),
    (
        Some("DSA-SHA"),
        Some("dsaWithSHA"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x0D],
    ),
    (
        Some("DSA-old"),
        Some("dsaEncryption-old"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x0C],
    ),
    (
        Some("PBE-SHA1-RC2-64"),
        Some("pbeWithSHA1AndRC2-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0B],
    ),
    (
        Some("PBKDF2"),
        Some("PBKDF2"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0C],
    ),
    (
        Some("DSA-SHA1-old"),
        Some("dsaWithSHA1-old"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x1B],
    ),
    (
        Some("nsCertType"),
        Some("Netscape Cert Type"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x01],
    ),
    (
        Some("nsBaseUrl"),
        Some("Netscape Base Url"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x02],
    ),
    (
        Some("nsRevocationUrl"),
        Some("Netscape Revocation Url"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x03],
    ),
    (
        Some("nsCaRevocationUrl"),
        Some("Netscape CA Revocation Url"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x04],
    ),
    (
        Some("nsRenewalUrl"),
        Some("Netscape Renewal Url"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x07],
    ),
    (
        Some("nsCaPolicyUrl"),
        Some("Netscape CA Policy Url"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x08],
    ),
    (
        Some("nsSslServerName"),
        Some("Netscape SSL Server Name"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x0C],
    ),
    (
        Some("nsComment"),
        Some("Netscape Comment"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x01, 0x0D],
    ),
    (
        Some("nsCertSequence"),
        Some("Netscape Certificate Sequence"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x02, 0x05],
    ),
    (Some("DESX-CBC"), Some("desx-cbc"), &[]),
    (Some("id-ce"), Some("id-ce"), &[0x55, 0x1D]),
    (
        Some("subjectKeyIdentifier"),
        Some("X509v3 Subject Key Identifier"),
        &[0x55, 0x1D, 0x0E],
    ),
    (
        Some("keyUsage"),
        Some("X509v3 Key Usage"),
        &[0x55, 0x1D, 0x0F],
    ),
    (
        Some("privateKeyUsagePeriod"),
        Some("X509v3 Private Key Usage Period"),
        &[0x55, 0x1D, 0x10],
    ),
    (
        Some("subjectAltName"),
        Some("X509v3 Subject Alternative Name"),
        &[0x55, 0x1D, 0x11],
    ),
    (
        Some("issuerAltName"),
        Some("X509v3 Issuer Alternative Name"),
        &[0x55, 0x1D, 0x12],
    ),
    (
        Some("basicConstraints"),
        Some("X509v3 Basic Constraints"),
        &[0x55, 0x1D, 0x13],
    ),
    (
        Some("crlNumber"),
        Some("X509v3 CRL Number"),
        &[0x55, 0x1D, 0x14],
    ),
    (
        Some("certificatePolicies"),
        Some("X509v3 Certificate Policies"),
        &[0x55, 0x1D, 0x20],
    ),
    (
        Some("authorityKeyIdentifier"),
        Some("X509v3 Authority Key Identifier"),
        &[0x55, 0x1D, 0x23],
    ),
    (
        Some("BF-CBC"),
        Some("bf-cbc"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x97, 0x55, 0x01, 0x02],
    ),
    (Some("BF-ECB"), Some("bf-ecb"), &[]),
    (Some("BF-CFB"), Some("bf-cfb"), &[]),
    (Some("BF-OFB"), Some("bf-ofb"), &[]),
    (Some("MDC2"), Some("mdc2"), &[0x55, 0x08, 0x03, 0x65]),
    (
        Some("RSA-MDC2"),
        Some("mdc2WithRSA"),
        &[0x55, 0x08, 0x03, 0x64],
    ),
    (Some("RC4-40"), Some("rc4-40"), &[]),
    (Some("RC2-40-CBC"), Some("rc2-40-cbc"), &[]),
    (Some("GN"), Some("givenName"), &[0x55, 0x04, 0x2A]),
    (Some("SN"), Some("surname"), &[0x55, 0x04, 0x04]),
    (Some("initials"), Some("initials"), &[0x55, 0x04, 0x2B]),
    (
        Some("uid"),
        Some("uniqueIdentifier"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x2C],
    ),
    (
        Some("crlDistributionPoints"),
        Some("X509v3 CRL Distribution Points"),
        &[0x55, 0x1D, 0x1F],
    ),
    (
        Some("RSA-NP-MD5"),
        Some("md5WithRSA"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x03],
    ),
    (
        Some("serialNumber"),
        Some("serialNumber"),
        &[0x55, 0x04, 0x05],
    ),
    (Some("title"), Some("title"), &[0x55, 0x04, 0x0C]),
    (
        Some("description"),
        Some("description"),
        &[0x55, 0x04, 0x0D],
    ),
    (
        Some("CAST5-CBC"),
        Some("cast5-cbc"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF6, 0x7D, 0x07, 0x42, 0x0A],
    ),
    (Some("CAST5-ECB"), Some("cast5-ecb"), &[]),
    (Some("CAST5-CFB"), Some("cast5-cfb"), &[]),
    (Some("CAST5-OFB"), Some("cast5-ofb"), &[]),
    (
        Some("pbeWithMD5AndCast5CBC"),
        Some("pbeWithMD5AndCast5CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF6, 0x7D, 0x07, 0x42, 0x0C],
    ),
    (
        Some("DSA-SHA1"),
        Some("dsaWithSHA1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x38, 0x04, 0x03],
    ),
    (Some("MD5-SHA1"), Some("md5-sha1"), &[]),
    (
        Some("RSA-SHA1-2"),
        Some("sha1WithRSA"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x1D],
    ),
    (
        Some("DSA"),
        Some("dsaEncryption"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x38, 0x04, 0x01],
    ),
    (
        Some("RIPEMD160"),
        Some("ripemd160"),
        &[0x2B, 0x24, 0x03, 0x02, 0x01],
    ),
    (None, None, &[]),
    (
        Some("RSA-RIPEMD160"),
        Some("ripemd160WithRSA"),
        &[0x2B, 0x24, 0x03, 0x03, 0x01, 0x02],
    ),
    (
        Some("RC5-CBC"),
        Some("rc5-cbc"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x08],
    ),
    (Some("RC5-ECB"), Some("rc5-ecb"), &[]),
    (Some("RC5-CFB"), Some("rc5-cfb"), &[]),
    (Some("RC5-OFB"), Some("rc5-ofb"), &[]),
    (None, None, &[]),
    (
        Some("ZLIB"),
        Some("zlib compression"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x08,
        ],
    ),
    (
        Some("extendedKeyUsage"),
        Some("X509v3 Extended Key Usage"),
        &[0x55, 0x1D, 0x25],
    ),
    (
        Some("PKIX"),
        Some("PKIX"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07],
    ),
    (
        Some("id-kp"),
        Some("id-kp"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03],
    ),
    (
        Some("serverAuth"),
        Some("TLS Web Server Authentication"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01],
    ),
    (
        Some("clientAuth"),
        Some("TLS Web Client Authentication"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02],
    ),
    (
        Some("codeSigning"),
        Some("Code Signing"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x03],
    ),
    (
        Some("emailProtection"),
        Some("E-mail Protection"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x04],
    ),
    (
        Some("timeStamping"),
        Some("Time Stamping"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x08],
    ),
    (
        Some("msCodeInd"),
        Some("Microsoft Individual Code Signing"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x15],
    ),
    (
        Some("msCodeCom"),
        Some("Microsoft Commercial Code Signing"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x16],
    ),
    (
        Some("msCTLSign"),
        Some("Microsoft Trust List Signing"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0A, 0x03, 0x01],
    ),
    (
        Some("msSGC"),
        Some("Microsoft Server Gated Crypto"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0A, 0x03, 0x03],
    ),
    (
        Some("msEFS"),
        Some("Microsoft Encrypted File System"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x0A, 0x03, 0x04],
    ),
    (
        Some("nsSGC"),
        Some("Netscape Server Gated Crypto"),
        &[0x60, 0x86, 0x48, 0x01, 0x86, 0xF8, 0x42, 0x04, 0x01],
    ),
    (
        Some("deltaCRL"),
        Some("X509v3 Delta CRL Indicator"),
        &[0x55, 0x1D, 0x1B],
    ),
    (
        Some("CRLReason"),
        Some("X509v3 CRL Reason Code"),
        &[0x55, 0x1D, 0x15],
    ),
    (
        Some("invalidityDate"),
        Some("Invalidity Date"),
        &[0x55, 0x1D, 0x18],
    ),
    (
        Some("SXNetID"),
        Some("Strong Extranet ID"),
        &[0x2B, 0x65, 0x01, 0x04, 0x01],
    ),
    (
        Some("PBE-SHA1-RC4-128"),
        Some("pbeWithSHA1And128BitRC4"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x01],
    ),
    (
        Some("PBE-SHA1-RC4-40"),
        Some("pbeWithSHA1And40BitRC4"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x02],
    ),
    (
        Some("PBE-SHA1-3DES"),
        Some("pbeWithSHA1And3-KeyTripleDES-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x03],
    ),
    (
        Some("PBE-SHA1-2DES"),
        Some("pbeWithSHA1And2-KeyTripleDES-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x04],
    ),
    (
        Some("PBE-SHA1-RC2-128"),
        Some("pbeWithSHA1And128BitRC2-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x05],
    ),
    (
        Some("PBE-SHA1-RC2-40"),
        Some("pbeWithSHA1And40BitRC2-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x06],
    ),
    (
        Some("keyBag"),
        Some("keyBag"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x01,
        ],
    ),
    (
        Some("pkcs8ShroudedKeyBag"),
        Some("pkcs8ShroudedKeyBag"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x02,
        ],
    ),
    (
        Some("certBag"),
        Some("certBag"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x03,
        ],
    ),
    (
        Some("crlBag"),
        Some("crlBag"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x04,
        ],
    ),
    (
        Some("secretBag"),
        Some("secretBag"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x05,
        ],
    ),
    (
        Some("safeContentsBag"),
        Some("safeContentsBag"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01, 0x06,
        ],
    ),
    (
        Some("friendlyName"),
        Some("friendlyName"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x14],
    ),
    (
        Some("localKeyID"),
        Some("localKeyID"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x15],
    ),
    (
        Some("x509Certificate"),
        Some("x509Certificate"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x16, 0x01],
    ),
    (
        Some("sdsiCertificate"),
        Some("sdsiCertificate"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x16, 0x02],
    ),
    (
        Some("x509Crl"),
        Some("x509Crl"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x17, 0x01],
    ),
    (
        Some("PBES2"),
        Some("PBES2"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0D],
    ),
    (
        Some("PBMAC1"),
        Some("PBMAC1"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0E],
    ),
    (
        Some("hmacWithSHA1"),
        Some("hmacWithSHA1"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x07],
    ),
    (
        Some("id-qt-cps"),
        Some("Policy Qualifier CPS"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x02, 0x01],
    ),
    (
        Some("id-qt-unotice"),
        Some("Policy Qualifier User Notice"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x02, 0x02],
    ),
    (Some("RC2-64-CBC"), Some("rc2-64-cbc"), &[]),
    (
        Some("SMIME-CAPS"),
        Some("S/MIME Capabilities"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x0F],
    ),
    (
        Some("PBE-MD2-RC2-64"),
        Some("pbeWithMD2AndRC2-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x04],
    ),
    (
        Some("PBE-MD5-RC2-64"),
        Some("pbeWithMD5AndRC2-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x06],
    ),
    (
        Some("PBE-SHA1-DES"),
        Some("pbeWithSHA1AndDES-CBC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0A],
    ),
    (
        Some("msExtReq"),
        Some("Microsoft Extension Request"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x0E],
    ),
    (
        Some("extReq"),
        Some("Extension Request"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x0E],
    ),
    (Some("name"), Some("name"), &[0x55, 0x04, 0x29]),
    (
        Some("dnQualifier"),
        Some("dnQualifier"),
        &[0x55, 0x04, 0x2E],
    ),
    (
        Some("id-pe"),
        Some("id-pe"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01],
    ),
    (
        Some("id-ad"),
        Some("id-ad"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30],
    ),
    (
        Some("authorityInfoAccess"),
        Some("Authority Information Access"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x01],
    ),
    (
        Some("OCSP"),
        Some("OCSP"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01],
    ),
    (
        Some("caIssuers"),
        Some("CA Issuers"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x02],
    ),
    (
        Some("OCSPSigning"),
        Some("OCSP Signing"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x09],
    ),
    (Some("ISO"), Some("iso"), &[]),
    (Some("member-body"), Some("ISO Member Body"), &[0x2A]),
    (
        Some("ISO-US"),
        Some("ISO US Member Body"),
        &[0x2A, 0x86, 0x48],
    ),
    (
        Some("X9-57"),
        Some("X9.57"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x38],
    ),
    (
        Some("X9cm"),
        Some("X9.57 CM ?"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x38, 0x04],
    ),
    (
        Some("pkcs1"),
        Some("pkcs1"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01],
    ),
    (
        Some("pkcs5"),
        Some("pkcs5"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05],
    ),
    (
        Some("SMIME"),
        Some("S/MIME"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10],
    ),
    (
        Some("id-smime-mod"),
        Some("id-smime-mod"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00],
    ),
    (
        Some("id-smime-ct"),
        Some("id-smime-ct"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01],
    ),
    (
        Some("id-smime-aa"),
        Some("id-smime-aa"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02],
    ),
    (
        Some("id-smime-alg"),
        Some("id-smime-alg"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03],
    ),
    (
        Some("id-smime-cd"),
        Some("id-smime-cd"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x04],
    ),
    (
        Some("id-smime-spq"),
        Some("id-smime-spq"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x05],
    ),
    (
        Some("id-smime-cti"),
        Some("id-smime-cti"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x06],
    ),
    (
        Some("id-smime-mod-cms"),
        Some("id-smime-mod-cms"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x01,
        ],
    ),
    (
        Some("id-smime-mod-ess"),
        Some("id-smime-mod-ess"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x02,
        ],
    ),
    (
        Some("id-smime-mod-oid"),
        Some("id-smime-mod-oid"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x03,
        ],
    ),
    (
        Some("id-smime-mod-msg-v3"),
        Some("id-smime-mod-msg-v3"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x04,
        ],
    ),
    (
        Some("id-smime-mod-ets-eSignature-88"),
        Some("id-smime-mod-ets-eSignature-88"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x05,
        ],
    ),
    (
        Some("id-smime-mod-ets-eSignature-97"),
        Some("id-smime-mod-ets-eSignature-97"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x06,
        ],
    ),
    (
        Some("id-smime-mod-ets-eSigPolicy-88"),
        Some("id-smime-mod-ets-eSigPolicy-88"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x07,
        ],
    ),
    (
        Some("id-smime-mod-ets-eSigPolicy-97"),
        Some("id-smime-mod-ets-eSigPolicy-97"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x00, 0x08,
        ],
    ),
    (
        Some("id-smime-ct-receipt"),
        Some("id-smime-ct-receipt"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x01,
        ],
    ),
    (
        Some("id-smime-ct-authData"),
        Some("id-smime-ct-authData"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x02,
        ],
    ),
    (
        Some("id-smime-ct-publishCert"),
        Some("id-smime-ct-publishCert"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x03,
        ],
    ),
    (
        Some("id-smime-ct-TSTInfo"),
        Some("id-smime-ct-TSTInfo"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x04,
        ],
    ),
    (
        Some("id-smime-ct-TDTInfo"),
        Some("id-smime-ct-TDTInfo"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x05,
        ],
    ),
    (
        Some("id-smime-ct-contentInfo"),
        Some("id-smime-ct-contentInfo"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x06,
        ],
    ),
    (
        Some("id-smime-ct-DVCSRequestData"),
        Some("id-smime-ct-DVCSRequestData"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x07,
        ],
    ),
    (
        Some("id-smime-ct-DVCSResponseData"),
        Some("id-smime-ct-DVCSResponseData"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x08,
        ],
    ),
    (
        Some("id-smime-aa-receiptRequest"),
        Some("id-smime-aa-receiptRequest"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x01,
        ],
    ),
    (
        Some("id-smime-aa-securityLabel"),
        Some("id-smime-aa-securityLabel"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x02,
        ],
    ),
    (
        Some("id-smime-aa-mlExpandHistory"),
        Some("id-smime-aa-mlExpandHistory"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x03,
        ],
    ),
    (
        Some("id-smime-aa-contentHint"),
        Some("id-smime-aa-contentHint"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x04,
        ],
    ),
    (
        Some("id-smime-aa-msgSigDigest"),
        Some("id-smime-aa-msgSigDigest"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x05,
        ],
    ),
    (
        Some("id-smime-aa-encapContentType"),
        Some("id-smime-aa-encapContentType"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x06,
        ],
    ),
    (
        Some("id-smime-aa-contentIdentifier"),
        Some("id-smime-aa-contentIdentifier"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x07,
        ],
    ),
    (
        Some("id-smime-aa-macValue"),
        Some("id-smime-aa-macValue"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x08,
        ],
    ),
    (
        Some("id-smime-aa-equivalentLabels"),
        Some("id-smime-aa-equivalentLabels"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x09,
        ],
    ),
    (
        Some("id-smime-aa-contentReference"),
        Some("id-smime-aa-contentReference"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0A,
        ],
    ),
    (
        Some("id-smime-aa-encrypKeyPref"),
        Some("id-smime-aa-encrypKeyPref"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0B,
        ],
    ),
    (
        Some("id-smime-aa-signingCertificate"),
        Some("id-smime-aa-signingCertificate"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0C,
        ],
    ),
    (
        Some("id-smime-aa-smimeEncryptCerts"),
        Some("id-smime-aa-smimeEncryptCerts"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0D,
        ],
    ),
    (
        Some("id-smime-aa-timeStampToken"),
        Some("id-smime-aa-timeStampToken"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0E,
        ],
    ),
    (
        Some("id-smime-aa-ets-sigPolicyId"),
        Some("id-smime-aa-ets-sigPolicyId"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0F,
        ],
    ),
    (
        Some("id-smime-aa-ets-commitmentType"),
        Some("id-smime-aa-ets-commitmentType"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x10,
        ],
    ),
    (
        Some("id-smime-aa-ets-signerLocation"),
        Some("id-smime-aa-ets-signerLocation"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x11,
        ],
    ),
    (
        Some("id-smime-aa-ets-signerAttr"),
        Some("id-smime-aa-ets-signerAttr"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x12,
        ],
    ),
    (
        Some("id-smime-aa-ets-otherSigCert"),
        Some("id-smime-aa-ets-otherSigCert"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x13,
        ],
    ),
    (
        Some("id-smime-aa-ets-contentTimestamp"),
        Some("id-smime-aa-ets-contentTimestamp"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x14,
        ],
    ),
    (
        Some("id-smime-aa-ets-CertificateRefs"),
        Some("id-smime-aa-ets-CertificateRefs"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x15,
        ],
    ),
    (
        Some("id-smime-aa-ets-RevocationRefs"),
        Some("id-smime-aa-ets-RevocationRefs"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x16,
        ],
    ),
    (
        Some("id-smime-aa-ets-certValues"),
        Some("id-smime-aa-ets-certValues"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x17,
        ],
    ),
    (
        Some("id-smime-aa-ets-revocationValues"),
        Some("id-smime-aa-ets-revocationValues"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x18,
        ],
    ),
    (
        Some("id-smime-aa-ets-escTimeStamp"),
        Some("id-smime-aa-ets-escTimeStamp"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x19,
        ],
    ),
    (
        Some("id-smime-aa-ets-certCRLTimestamp"),
        Some("id-smime-aa-ets-certCRLTimestamp"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x1A,
        ],
    ),
    (
        Some("id-smime-aa-ets-archiveTimeStamp"),
        Some("id-smime-aa-ets-archiveTimeStamp"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x1B,
        ],
    ),
    (
        Some("id-smime-aa-signatureType"),
        Some("id-smime-aa-signatureType"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x1C,
        ],
    ),
    (
        Some("id-smime-aa-dvcs-dvc"),
        Some("id-smime-aa-dvcs-dvc"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x1D,
        ],
    ),
    (
        Some("id-smime-alg-ESDHwith3DES"),
        Some("id-smime-alg-ESDHwith3DES"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x01,
        ],
    ),
    (
        Some("id-smime-alg-ESDHwithRC2"),
        Some("id-smime-alg-ESDHwithRC2"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x02,
        ],
    ),
    (
        Some("id-smime-alg-3DESwrap"),
        Some("id-smime-alg-3DESwrap"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x03,
        ],
    ),
    (
        Some("id-smime-alg-RC2wrap"),
        Some("id-smime-alg-RC2wrap"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x04,
        ],
    ),
    (
        Some("id-smime-alg-ESDH"),
        Some("id-smime-alg-ESDH"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x05,
        ],
    ),
    (
        Some("id-smime-alg-CMS3DESwrap"),
        Some("id-smime-alg-CMS3DESwrap"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x06,
        ],
    ),
    (
        Some("id-smime-alg-CMSRC2wrap"),
        Some("id-smime-alg-CMSRC2wrap"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x07,
        ],
    ),
    (
        Some("id-smime-cd-ldap"),
        Some("id-smime-cd-ldap"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x04, 0x01,
        ],
    ),
    (
        Some("id-smime-spq-ets-sqt-uri"),
        Some("id-smime-spq-ets-sqt-uri"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x05, 0x01,
        ],
    ),
    (
        Some("id-smime-spq-ets-sqt-unotice"),
        Some("id-smime-spq-ets-sqt-unotice"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x05, 0x02,
        ],
    ),
    (
        Some("id-smime-cti-ets-proofOfOrigin"),
        Some("id-smime-cti-ets-proofOfOrigin"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x06, 0x01,
        ],
    ),
    (
        Some("id-smime-cti-ets-proofOfReceipt"),
        Some("id-smime-cti-ets-proofOfReceipt"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x06, 0x02,
        ],
    ),
    (
        Some("id-smime-cti-ets-proofOfDelivery"),
        Some("id-smime-cti-ets-proofOfDelivery"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x06, 0x03,
        ],
    ),
    (
        Some("id-smime-cti-ets-proofOfSender"),
        Some("id-smime-cti-ets-proofOfSender"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x06, 0x04,
        ],
    ),
    (
        Some("id-smime-cti-ets-proofOfApproval"),
        Some("id-smime-cti-ets-proofOfApproval"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x06, 0x05,
        ],
    ),
    (
        Some("id-smime-cti-ets-proofOfCreation"),
        Some("id-smime-cti-ets-proofOfCreation"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x06, 0x06,
        ],
    ),
    (
        Some("MD4"),
        Some("md4"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x04],
    ),
    (
        Some("id-pkix-mod"),
        Some("id-pkix-mod"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00],
    ),
    (
        Some("id-qt"),
        Some("id-qt"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x02],
    ),
    (
        Some("id-it"),
        Some("id-it"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04],
    ),
    (
        Some("id-pkip"),
        Some("id-pkip"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05],
    ),
    (
        Some("id-alg"),
        Some("id-alg"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x06],
    ),
    (
        Some("id-cmc"),
        Some("id-cmc"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07],
    ),
    (
        Some("id-on"),
        Some("id-on"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08],
    ),
    (
        Some("id-pda"),
        Some("id-pda"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x09],
    ),
    (
        Some("id-aca"),
        Some("id-aca"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0A],
    ),
    (
        Some("id-qcs"),
        Some("id-qcs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0B],
    ),
    (
        Some("id-cct"),
        Some("id-cct"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0C],
    ),
    (
        Some("id-pkix1-explicit-88"),
        Some("id-pkix1-explicit-88"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x01],
    ),
    (
        Some("id-pkix1-implicit-88"),
        Some("id-pkix1-implicit-88"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x02],
    ),
    (
        Some("id-pkix1-explicit-93"),
        Some("id-pkix1-explicit-93"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x03],
    ),
    (
        Some("id-pkix1-implicit-93"),
        Some("id-pkix1-implicit-93"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x04],
    ),
    (
        Some("id-mod-crmf"),
        Some("id-mod-crmf"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x05],
    ),
    (
        Some("id-mod-cmc"),
        Some("id-mod-cmc"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x06],
    ),
    (
        Some("id-mod-kea-profile-88"),
        Some("id-mod-kea-profile-88"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x07],
    ),
    (
        Some("id-mod-kea-profile-93"),
        Some("id-mod-kea-profile-93"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x08],
    ),
    (
        Some("id-mod-cmp"),
        Some("id-mod-cmp"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x09],
    ),
    (
        Some("id-mod-qualified-cert-88"),
        Some("id-mod-qualified-cert-88"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x0A],
    ),
    (
        Some("id-mod-qualified-cert-93"),
        Some("id-mod-qualified-cert-93"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x0B],
    ),
    (
        Some("id-mod-attribute-cert"),
        Some("id-mod-attribute-cert"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x0C],
    ),
    (
        Some("id-mod-timestamp-protocol"),
        Some("id-mod-timestamp-protocol"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x0D],
    ),
    (
        Some("id-mod-ocsp"),
        Some("id-mod-ocsp"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x0E],
    ),
    (
        Some("id-mod-dvcs"),
        Some("id-mod-dvcs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x0F],
    ),
    (
        Some("id-mod-cmp2000"),
        Some("id-mod-cmp2000"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x00, 0x10],
    ),
    (
        Some("biometricInfo"),
        Some("Biometric Info"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x02],
    ),
    (
        Some("qcStatements"),
        Some("qcStatements"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x03],
    ),
    (
        Some("ac-auditEntity"),
        Some("ac-auditEntity"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x04],
    ),
    (
        Some("ac-targeting"),
        Some("ac-targeting"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x05],
    ),
    (
        Some("aaControls"),
        Some("aaControls"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x06],
    ),
    (
        Some("sbgp-ipAddrBlock"),
        Some("sbgp-ipAddrBlock"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x07],
    ),
    (
        Some("sbgp-autonomousSysNum"),
        Some("sbgp-autonomousSysNum"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x08],
    ),
    (
        Some("sbgp-routerIdentifier"),
        Some("sbgp-routerIdentifier"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x09],
    ),
    (
        Some("textNotice"),
        Some("textNotice"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x02, 0x03],
    ),
    (
        Some("ipsecEndSystem"),
        Some("IPSec End System"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x05],
    ),
    (
        Some("ipsecTunnel"),
        Some("IPSec Tunnel"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x06],
    ),
    (
        Some("ipsecUser"),
        Some("IPSec User"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x07],
    ),
    (
        Some("DVCS"),
        Some("dvcs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x0A],
    ),
    (
        Some("id-it-caProtEncCert"),
        Some("id-it-caProtEncCert"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x01],
    ),
    (
        Some("id-it-signKeyPairTypes"),
        Some("id-it-signKeyPairTypes"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x02],
    ),
    (
        Some("id-it-encKeyPairTypes"),
        Some("id-it-encKeyPairTypes"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x03],
    ),
    (
        Some("id-it-preferredSymmAlg"),
        Some("id-it-preferredSymmAlg"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x04],
    ),
    (
        Some("id-it-caKeyUpdateInfo"),
        Some("id-it-caKeyUpdateInfo"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x05],
    ),
    (
        Some("id-it-currentCRL"),
        Some("id-it-currentCRL"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x06],
    ),
    (
        Some("id-it-unsupportedOIDs"),
        Some("id-it-unsupportedOIDs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x07],
    ),
    (
        Some("id-it-subscriptionRequest"),
        Some("id-it-subscriptionRequest"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x08],
    ),
    (
        Some("id-it-subscriptionResponse"),
        Some("id-it-subscriptionResponse"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x09],
    ),
    (
        Some("id-it-keyPairParamReq"),
        Some("id-it-keyPairParamReq"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x0A],
    ),
    (
        Some("id-it-keyPairParamRep"),
        Some("id-it-keyPairParamRep"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x0B],
    ),
    (
        Some("id-it-revPassphrase"),
        Some("id-it-revPassphrase"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x0C],
    ),
    (
        Some("id-it-implicitConfirm"),
        Some("id-it-implicitConfirm"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x0D],
    ),
    (
        Some("id-it-confirmWaitTime"),
        Some("id-it-confirmWaitTime"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x0E],
    ),
    (
        Some("id-it-origPKIMessage"),
        Some("id-it-origPKIMessage"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x0F],
    ),
    (
        Some("id-regCtrl"),
        Some("id-regCtrl"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x01],
    ),
    (
        Some("id-regInfo"),
        Some("id-regInfo"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x02],
    ),
    (
        Some("id-regCtrl-regToken"),
        Some("id-regCtrl-regToken"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x01, 0x01],
    ),
    (
        Some("id-regCtrl-authenticator"),
        Some("id-regCtrl-authenticator"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x01, 0x02],
    ),
    (
        Some("id-regCtrl-pkiPublicationInfo"),
        Some("id-regCtrl-pkiPublicationInfo"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x01, 0x03],
    ),
    (
        Some("id-regCtrl-pkiArchiveOptions"),
        Some("id-regCtrl-pkiArchiveOptions"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x01, 0x04],
    ),
    (
        Some("id-regCtrl-oldCertID"),
        Some("id-regCtrl-oldCertID"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x01, 0x05],
    ),
    (
        Some("id-regCtrl-protocolEncrKey"),
        Some("id-regCtrl-protocolEncrKey"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x01, 0x06],
    ),
    (
        Some("id-regInfo-utf8Pairs"),
        Some("id-regInfo-utf8Pairs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x02, 0x01],
    ),
    (
        Some("id-regInfo-certReq"),
        Some("id-regInfo-certReq"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x05, 0x02, 0x02],
    ),
    (
        Some("id-alg-des40"),
        Some("id-alg-des40"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x06, 0x01],
    ),
    (
        Some("id-alg-noSignature"),
        Some("id-alg-noSignature"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x06, 0x02],
    ),
    (
        Some("id-alg-dh-sig-hmac-sha1"),
        Some("id-alg-dh-sig-hmac-sha1"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x06, 0x03],
    ),
    (
        Some("id-alg-dh-pop"),
        Some("id-alg-dh-pop"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x06, 0x04],
    ),
    (
        Some("id-cmc-statusInfo"),
        Some("id-cmc-statusInfo"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x01],
    ),
    (
        Some("id-cmc-identification"),
        Some("id-cmc-identification"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x02],
    ),
    (
        Some("id-cmc-identityProof"),
        Some("id-cmc-identityProof"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x03],
    ),
    (
        Some("id-cmc-dataReturn"),
        Some("id-cmc-dataReturn"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x04],
    ),
    (
        Some("id-cmc-transactionId"),
        Some("id-cmc-transactionId"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x05],
    ),
    (
        Some("id-cmc-senderNonce"),
        Some("id-cmc-senderNonce"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x06],
    ),
    (
        Some("id-cmc-recipientNonce"),
        Some("id-cmc-recipientNonce"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x07],
    ),
    (
        Some("id-cmc-addExtensions"),
        Some("id-cmc-addExtensions"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x08],
    ),
    (
        Some("id-cmc-encryptedPOP"),
        Some("id-cmc-encryptedPOP"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x09],
    ),
    (
        Some("id-cmc-decryptedPOP"),
        Some("id-cmc-decryptedPOP"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x0A],
    ),
    (
        Some("id-cmc-lraPOPWitness"),
        Some("id-cmc-lraPOPWitness"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x0B],
    ),
    (
        Some("id-cmc-getCert"),
        Some("id-cmc-getCert"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x0F],
    ),
    (
        Some("id-cmc-getCRL"),
        Some("id-cmc-getCRL"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x10],
    ),
    (
        Some("id-cmc-revokeRequest"),
        Some("id-cmc-revokeRequest"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x11],
    ),
    (
        Some("id-cmc-regInfo"),
        Some("id-cmc-regInfo"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x12],
    ),
    (
        Some("id-cmc-responseInfo"),
        Some("id-cmc-responseInfo"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x13],
    ),
    (
        Some("id-cmc-queryPending"),
        Some("id-cmc-queryPending"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x15],
    ),
    (
        Some("id-cmc-popLinkRandom"),
        Some("id-cmc-popLinkRandom"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x16],
    ),
    (
        Some("id-cmc-popLinkWitness"),
        Some("id-cmc-popLinkWitness"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x17],
    ),
    (
        Some("id-cmc-confirmCertAcceptance"),
        Some("id-cmc-confirmCertAcceptance"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x07, 0x18],
    ),
    (
        Some("id-on-personalData"),
        Some("id-on-personalData"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x01],
    ),
    (
        Some("id-pda-dateOfBirth"),
        Some("id-pda-dateOfBirth"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x09, 0x01],
    ),
    (
        Some("id-pda-placeOfBirth"),
        Some("id-pda-placeOfBirth"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x09, 0x02],
    ),
    (None, None, &[]),
    (
        Some("id-pda-gender"),
        Some("id-pda-gender"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x09, 0x03],
    ),
    (
        Some("id-pda-countryOfCitizenship"),
        Some("id-pda-countryOfCitizenship"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x09, 0x04],
    ),
    (
        Some("id-pda-countryOfResidence"),
        Some("id-pda-countryOfResidence"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x09, 0x05],
    ),
    (
        Some("id-aca-authenticationInfo"),
        Some("id-aca-authenticationInfo"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0A, 0x01],
    ),
    (
        Some("id-aca-accessIdentity"),
        Some("id-aca-accessIdentity"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0A, 0x02],
    ),
    (
        Some("id-aca-chargingIdentity"),
        Some("id-aca-chargingIdentity"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0A, 0x03],
    ),
    (
        Some("id-aca-group"),
        Some("id-aca-group"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0A, 0x04],
    ),
    (
        Some("id-aca-role"),
        Some("id-aca-role"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0A, 0x05],
    ),
    (
        Some("id-qcs-pkixQCSyntax-v1"),
        Some("id-qcs-pkixQCSyntax-v1"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0B, 0x01],
    ),
    (
        Some("id-cct-crs"),
        Some("id-cct-crs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0C, 0x01],
    ),
    (
        Some("id-cct-PKIData"),
        Some("id-cct-PKIData"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0C, 0x02],
    ),
    (
        Some("id-cct-PKIResponse"),
        Some("id-cct-PKIResponse"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0C, 0x03],
    ),
    (
        Some("ad_timestamping"),
        Some("AD Time Stamping"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x03],
    ),
    (
        Some("AD_DVCS"),
        Some("ad dvcs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x04],
    ),
    (
        Some("basicOCSPResponse"),
        Some("Basic OCSP Response"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x01],
    ),
    (
        Some("Nonce"),
        Some("OCSP Nonce"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x02],
    ),
    (
        Some("CrlID"),
        Some("OCSP CRL ID"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x03],
    ),
    (
        Some("acceptableResponses"),
        Some("Acceptable OCSP Responses"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x04],
    ),
    (
        Some("noCheck"),
        Some("OCSP No Check"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x05],
    ),
    (
        Some("archiveCutoff"),
        Some("OCSP Archive Cutoff"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x06],
    ),
    (
        Some("serviceLocator"),
        Some("OCSP Service Locator"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x07],
    ),
    (
        Some("extendedStatus"),
        Some("Extended OCSP Status"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x08],
    ),
    (
        Some("valid"),
        Some("valid"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x09],
    ),
    (
        Some("path"),
        Some("path"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x0A],
    ),
    (
        Some("trustRoot"),
        Some("Trust Root"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x0B],
    ),
    (
        Some("algorithm"),
        Some("algorithm"),
        &[0x2B, 0x0E, 0x03, 0x02],
    ),
    (
        Some("rsaSignature"),
        Some("rsaSignature"),
        &[0x2B, 0x0E, 0x03, 0x02, 0x0B],
    ),
    (
        Some("X500algorithms"),
        Some("directory services - algorithms"),
        &[0x55, 0x08],
    ),
    (Some("ORG"), Some("org"), &[0x2B]),
    (Some("DOD"), Some("dod"), &[0x2B, 0x06]),
    (Some("IANA"), Some("iana"), &[0x2B, 0x06, 0x01]),
    (
        Some("directory"),
        Some("Directory"),
        &[0x2B, 0x06, 0x01, 0x01],
    ),
    (Some("mgmt"), Some("Management"), &[0x2B, 0x06, 0x01, 0x02]),
    (
        Some("experimental"),
        Some("Experimental"),
        &[0x2B, 0x06, 0x01, 0x03],
    ),
    (Some("private"), Some("Private"), &[0x2B, 0x06, 0x01, 0x04]),
    (
        Some("security"),
        Some("Security"),
        &[0x2B, 0x06, 0x01, 0x05],
    ),
    (Some("snmpv2"), Some("SNMPv2"), &[0x2B, 0x06, 0x01, 0x06]),
    (Some("Mail"), Some("Mail"), &[0x2B, 0x06, 0x01, 0x07]),
    (
        Some("enterprises"),
        Some("Enterprises"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01],
    ),
    (
        Some("dcobject"),
        Some("dcObject"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x8B, 0x3A, 0x82, 0x58],
    ),
    (
        Some("DC"),
        Some("domainComponent"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x19],
    ),
    (
        Some("domain"),
        Some("Domain"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x0D],
    ),
    (Some("NULL"), Some("NULL"), &[]),
    (
        Some("selected-attribute-types"),
        Some("Selected Attribute Types"),
        &[0x55, 0x01, 0x05],
    ),
    (
        Some("clearance"),
        Some("clearance"),
        &[0x55, 0x01, 0x05, 0x37],
    ),
    (
        Some("RSA-MD4"),
        Some("md4WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x03],
    ),
    (
        Some("ac-proxying"),
        Some("ac-proxying"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x0A],
    ),
    (
        Some("subjectInfoAccess"),
        Some("Subject Information Access"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x0B],
    ),
    (
        Some("id-aca-encAttrs"),
        Some("id-aca-encAttrs"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0A, 0x06],
    ),
    (Some("role"), Some("role"), &[0x55, 0x04, 0x48]),
    (
        Some("policyConstraints"),
        Some("X509v3 Policy Constraints"),
        &[0x55, 0x1D, 0x24],
    ),
    (
        Some("targetInformation"),
        Some("X509v3 AC Targeting"),
        &[0x55, 0x1D, 0x37],
    ),
    (
        Some("noRevAvail"),
        Some("X509v3 No Revocation Available"),
        &[0x55, 0x1D, 0x38],
    ),
    (Some("NULL"), Some("NULL"), &[]),
    (
        Some("ansi-X9-62"),
        Some("ANSI X9.62"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D],
    ),
    (
        Some("prime-field"),
        Some("prime-field"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x01, 0x01],
    ),
    (
        Some("characteristic-two-field"),
        Some("characteristic-two-field"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x01, 0x02],
    ),
    (
        Some("id-ecPublicKey"),
        Some("id-ecPublicKey"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01],
    ),
    (
        Some("prime192v1"),
        Some("prime192v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x01],
    ),
    (
        Some("prime192v2"),
        Some("prime192v2"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x02],
    ),
    (
        Some("prime192v3"),
        Some("prime192v3"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x03],
    ),
    (
        Some("prime239v1"),
        Some("prime239v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x04],
    ),
    (
        Some("prime239v2"),
        Some("prime239v2"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x05],
    ),
    (
        Some("prime239v3"),
        Some("prime239v3"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x06],
    ),
    (
        Some("prime256v1"),
        Some("prime256v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07],
    ),
    (
        Some("ecdsa-with-SHA1"),
        Some("ecdsa-with-SHA1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x01],
    ),
    (
        Some("CSPName"),
        Some("Microsoft CSP Name"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x11, 0x01],
    ),
    (
        Some("AES-128-ECB"),
        Some("aes-128-ecb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x01],
    ),
    (
        Some("AES-128-CBC"),
        Some("aes-128-cbc"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02],
    ),
    (
        Some("AES-128-OFB"),
        Some("aes-128-ofb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x03],
    ),
    (
        Some("AES-128-CFB"),
        Some("aes-128-cfb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x04],
    ),
    (
        Some("AES-192-ECB"),
        Some("aes-192-ecb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x15],
    ),
    (
        Some("AES-192-CBC"),
        Some("aes-192-cbc"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x16],
    ),
    (
        Some("AES-192-OFB"),
        Some("aes-192-ofb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x17],
    ),
    (
        Some("AES-192-CFB"),
        Some("aes-192-cfb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x18],
    ),
    (
        Some("AES-256-ECB"),
        Some("aes-256-ecb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x29],
    ),
    (
        Some("AES-256-CBC"),
        Some("aes-256-cbc"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2A],
    ),
    (
        Some("AES-256-OFB"),
        Some("aes-256-ofb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2B],
    ),
    (
        Some("AES-256-CFB"),
        Some("aes-256-cfb"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2C],
    ),
    (
        Some("holdInstructionCode"),
        Some("Hold Instruction Code"),
        &[0x55, 0x1D, 0x17],
    ),
    (
        Some("holdInstructionNone"),
        Some("Hold Instruction None"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x38, 0x02, 0x01],
    ),
    (
        Some("holdInstructionCallIssuer"),
        Some("Hold Instruction Call Issuer"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x38, 0x02, 0x02],
    ),
    (
        Some("holdInstructionReject"),
        Some("Hold Instruction Reject"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x38, 0x02, 0x03],
    ),
    (Some("data"), Some("data"), &[0x09]),
    (Some("pss"), Some("pss"), &[0x09, 0x92, 0x26]),
    (
        Some("ucl"),
        Some("ucl"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C],
    ),
    (
        Some("pilot"),
        Some("pilot"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64],
    ),
    (
        Some("pilotAttributeType"),
        Some("pilotAttributeType"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01],
    ),
    (
        Some("pilotAttributeSyntax"),
        Some("pilotAttributeSyntax"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x03],
    ),
    (
        Some("pilotObjectClass"),
        Some("pilotObjectClass"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04],
    ),
    (
        Some("pilotGroups"),
        Some("pilotGroups"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x0A],
    ),
    (
        Some("iA5StringSyntax"),
        Some("iA5StringSyntax"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x03, 0x04],
    ),
    (
        Some("caseIgnoreIA5StringSyntax"),
        Some("caseIgnoreIA5StringSyntax"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x03, 0x05],
    ),
    (
        Some("pilotObject"),
        Some("pilotObject"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x03],
    ),
    (
        Some("pilotPerson"),
        Some("pilotPerson"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x04],
    ),
    (
        Some("account"),
        Some("account"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x05],
    ),
    (
        Some("document"),
        Some("document"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x06],
    ),
    (
        Some("room"),
        Some("room"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x07],
    ),
    (
        Some("documentSeries"),
        Some("documentSeries"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x09],
    ),
    (
        Some("rFC822localPart"),
        Some("rFC822localPart"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x0E],
    ),
    (
        Some("dNSDomain"),
        Some("dNSDomain"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x0F],
    ),
    (
        Some("domainRelatedObject"),
        Some("domainRelatedObject"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x11],
    ),
    (
        Some("friendlyCountry"),
        Some("friendlyCountry"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x12],
    ),
    (
        Some("simpleSecurityObject"),
        Some("simpleSecurityObject"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x13],
    ),
    (
        Some("pilotOrganization"),
        Some("pilotOrganization"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x14],
    ),
    (
        Some("pilotDSA"),
        Some("pilotDSA"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x15],
    ),
    (
        Some("qualityLabelledData"),
        Some("qualityLabelledData"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x04, 0x16],
    ),
    (
        Some("UID"),
        Some("userId"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x01],
    ),
    (
        Some("textEncodedORAddress"),
        Some("textEncodedORAddress"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x02],
    ),
    (
        Some("mail"),
        Some("rfc822Mailbox"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x03],
    ),
    (
        Some("info"),
        Some("info"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x04],
    ),
    (
        Some("favouriteDrink"),
        Some("favouriteDrink"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x05],
    ),
    (
        Some("roomNumber"),
        Some("roomNumber"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x06],
    ),
    (
        Some("photo"),
        Some("photo"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x07],
    ),
    (
        Some("userClass"),
        Some("userClass"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x08],
    ),
    (
        Some("host"),
        Some("host"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x09],
    ),
    (
        Some("manager"),
        Some("manager"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x0A],
    ),
    (
        Some("documentIdentifier"),
        Some("documentIdentifier"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x0B],
    ),
    (
        Some("documentTitle"),
        Some("documentTitle"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x0C],
    ),
    (
        Some("documentVersion"),
        Some("documentVersion"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x0D],
    ),
    (
        Some("documentAuthor"),
        Some("documentAuthor"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x0E],
    ),
    (
        Some("documentLocation"),
        Some("documentLocation"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x0F],
    ),
    (
        Some("homeTelephoneNumber"),
        Some("homeTelephoneNumber"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x14],
    ),
    (
        Some("secretary"),
        Some("secretary"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x15],
    ),
    (
        Some("otherMailbox"),
        Some("otherMailbox"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x16],
    ),
    (
        Some("lastModifiedTime"),
        Some("lastModifiedTime"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x17],
    ),
    (
        Some("lastModifiedBy"),
        Some("lastModifiedBy"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x18],
    ),
    (
        Some("aRecord"),
        Some("aRecord"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x1A],
    ),
    (
        Some("pilotAttributeType27"),
        Some("pilotAttributeType27"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x1B],
    ),
    (
        Some("mXRecord"),
        Some("mXRecord"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x1C],
    ),
    (
        Some("nSRecord"),
        Some("nSRecord"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x1D],
    ),
    (
        Some("sOARecord"),
        Some("sOARecord"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x1E],
    ),
    (
        Some("cNAMERecord"),
        Some("cNAMERecord"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x1F],
    ),
    (
        Some("associatedDomain"),
        Some("associatedDomain"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x25],
    ),
    (
        Some("associatedName"),
        Some("associatedName"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x26],
    ),
    (
        Some("homePostalAddress"),
        Some("homePostalAddress"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x27],
    ),
    (
        Some("personalTitle"),
        Some("personalTitle"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x28],
    ),
    (
        Some("mobileTelephoneNumber"),
        Some("mobileTelephoneNumber"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x29],
    ),
    (
        Some("pagerTelephoneNumber"),
        Some("pagerTelephoneNumber"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x2A],
    ),
    (
        Some("friendlyCountryName"),
        Some("friendlyCountryName"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x2B],
    ),
    (
        Some("organizationalStatus"),
        Some("organizationalStatus"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x2D],
    ),
    (
        Some("janetMailbox"),
        Some("janetMailbox"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x2E],
    ),
    (
        Some("mailPreferenceOption"),
        Some("mailPreferenceOption"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x2F],
    ),
    (
        Some("buildingName"),
        Some("buildingName"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x30],
    ),
    (
        Some("dSAQuality"),
        Some("dSAQuality"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x31],
    ),
    (
        Some("singleLevelQuality"),
        Some("singleLevelQuality"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x32],
    ),
    (
        Some("subtreeMinimumQuality"),
        Some("subtreeMinimumQuality"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x33],
    ),
    (
        Some("subtreeMaximumQuality"),
        Some("subtreeMaximumQuality"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x34],
    ),
    (
        Some("personalSignature"),
        Some("personalSignature"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x35],
    ),
    (
        Some("dITRedirect"),
        Some("dITRedirect"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x36],
    ),
    (
        Some("audio"),
        Some("audio"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x37],
    ),
    (
        Some("documentPublisher"),
        Some("documentPublisher"),
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x38],
    ),
    (
        Some("x500UniqueIdentifier"),
        Some("x500UniqueIdentifier"),
        &[0x55, 0x04, 0x2D],
    ),
    (
        Some("mime-mhs"),
        Some("MIME MHS"),
        &[0x2B, 0x06, 0x01, 0x07, 0x01],
    ),
    (
        Some("mime-mhs-headings"),
        Some("mime-mhs-headings"),
        &[0x2B, 0x06, 0x01, 0x07, 0x01, 0x01],
    ),
    (
        Some("mime-mhs-bodies"),
        Some("mime-mhs-bodies"),
        &[0x2B, 0x06, 0x01, 0x07, 0x01, 0x02],
    ),
    (
        Some("id-hex-partial-message"),
        Some("id-hex-partial-message"),
        &[0x2B, 0x06, 0x01, 0x07, 0x01, 0x01, 0x01],
    ),
    (
        Some("id-hex-multipart-message"),
        Some("id-hex-multipart-message"),
        &[0x2B, 0x06, 0x01, 0x07, 0x01, 0x01, 0x02],
    ),
    (
        Some("generationQualifier"),
        Some("generationQualifier"),
        &[0x55, 0x04, 0x2C],
    ),
    (Some("pseudonym"), Some("pseudonym"), &[0x55, 0x04, 0x41]),
    (None, None, &[]),
    (
        Some("id-set"),
        Some("Secure Electronic Transactions"),
        &[0x67, 0x2A],
    ),
    (
        Some("set-ctype"),
        Some("content types"),
        &[0x67, 0x2A, 0x00],
    ),
    (
        Some("set-msgExt"),
        Some("message extensions"),
        &[0x67, 0x2A, 0x01],
    ),
    (Some("set-attr"), Some("set-attr"), &[0x67, 0x2A, 0x03]),
    (Some("set-policy"), Some("set-policy"), &[0x67, 0x2A, 0x05]),
    (
        Some("set-certExt"),
        Some("certificate extensions"),
        &[0x67, 0x2A, 0x07],
    ),
    (Some("set-brand"), Some("set-brand"), &[0x67, 0x2A, 0x08]),
    (
        Some("setct-PANData"),
        Some("setct-PANData"),
        &[0x67, 0x2A, 0x00, 0x00],
    ),
    (
        Some("setct-PANToken"),
        Some("setct-PANToken"),
        &[0x67, 0x2A, 0x00, 0x01],
    ),
    (
        Some("setct-PANOnly"),
        Some("setct-PANOnly"),
        &[0x67, 0x2A, 0x00, 0x02],
    ),
    (
        Some("setct-OIData"),
        Some("setct-OIData"),
        &[0x67, 0x2A, 0x00, 0x03],
    ),
    (
        Some("setct-PI"),
        Some("setct-PI"),
        &[0x67, 0x2A, 0x00, 0x04],
    ),
    (
        Some("setct-PIData"),
        Some("setct-PIData"),
        &[0x67, 0x2A, 0x00, 0x05],
    ),
    (
        Some("setct-PIDataUnsigned"),
        Some("setct-PIDataUnsigned"),
        &[0x67, 0x2A, 0x00, 0x06],
    ),
    (
        Some("setct-HODInput"),
        Some("setct-HODInput"),
        &[0x67, 0x2A, 0x00, 0x07],
    ),
    (
        Some("setct-AuthResBaggage"),
        Some("setct-AuthResBaggage"),
        &[0x67, 0x2A, 0x00, 0x08],
    ),
    (
        Some("setct-AuthRevReqBaggage"),
        Some("setct-AuthRevReqBaggage"),
        &[0x67, 0x2A, 0x00, 0x09],
    ),
    (
        Some("setct-AuthRevResBaggage"),
        Some("setct-AuthRevResBaggage"),
        &[0x67, 0x2A, 0x00, 0x0A],
    ),
    (
        Some("setct-CapTokenSeq"),
        Some("setct-CapTokenSeq"),
        &[0x67, 0x2A, 0x00, 0x0B],
    ),
    (
        Some("setct-PInitResData"),
        Some("setct-PInitResData"),
        &[0x67, 0x2A, 0x00, 0x0C],
    ),
    (
        Some("setct-PI-TBS"),
        Some("setct-PI-TBS"),
        &[0x67, 0x2A, 0x00, 0x0D],
    ),
    (
        Some("setct-PResData"),
        Some("setct-PResData"),
        &[0x67, 0x2A, 0x00, 0x0E],
    ),
    (
        Some("setct-AuthReqTBS"),
        Some("setct-AuthReqTBS"),
        &[0x67, 0x2A, 0x00, 0x10],
    ),
    (
        Some("setct-AuthResTBS"),
        Some("setct-AuthResTBS"),
        &[0x67, 0x2A, 0x00, 0x11],
    ),
    (
        Some("setct-AuthResTBSX"),
        Some("setct-AuthResTBSX"),
        &[0x67, 0x2A, 0x00, 0x12],
    ),
    (
        Some("setct-AuthTokenTBS"),
        Some("setct-AuthTokenTBS"),
        &[0x67, 0x2A, 0x00, 0x13],
    ),
    (
        Some("setct-CapTokenData"),
        Some("setct-CapTokenData"),
        &[0x67, 0x2A, 0x00, 0x14],
    ),
    (
        Some("setct-CapTokenTBS"),
        Some("setct-CapTokenTBS"),
        &[0x67, 0x2A, 0x00, 0x15],
    ),
    (
        Some("setct-AcqCardCodeMsg"),
        Some("setct-AcqCardCodeMsg"),
        &[0x67, 0x2A, 0x00, 0x16],
    ),
    (
        Some("setct-AuthRevReqTBS"),
        Some("setct-AuthRevReqTBS"),
        &[0x67, 0x2A, 0x00, 0x17],
    ),
    (
        Some("setct-AuthRevResData"),
        Some("setct-AuthRevResData"),
        &[0x67, 0x2A, 0x00, 0x18],
    ),
    (
        Some("setct-AuthRevResTBS"),
        Some("setct-AuthRevResTBS"),
        &[0x67, 0x2A, 0x00, 0x19],
    ),
    (
        Some("setct-CapReqTBS"),
        Some("setct-CapReqTBS"),
        &[0x67, 0x2A, 0x00, 0x1A],
    ),
    (
        Some("setct-CapReqTBSX"),
        Some("setct-CapReqTBSX"),
        &[0x67, 0x2A, 0x00, 0x1B],
    ),
    (
        Some("setct-CapResData"),
        Some("setct-CapResData"),
        &[0x67, 0x2A, 0x00, 0x1C],
    ),
    (
        Some("setct-CapRevReqTBS"),
        Some("setct-CapRevReqTBS"),
        &[0x67, 0x2A, 0x00, 0x1D],
    ),
    (
        Some("setct-CapRevReqTBSX"),
        Some("setct-CapRevReqTBSX"),
        &[0x67, 0x2A, 0x00, 0x1E],
    ),
    (
        Some("setct-CapRevResData"),
        Some("setct-CapRevResData"),
        &[0x67, 0x2A, 0x00, 0x1F],
    ),
    (
        Some("setct-CredReqTBS"),
        Some("setct-CredReqTBS"),
        &[0x67, 0x2A, 0x00, 0x20],
    ),
    (
        Some("setct-CredReqTBSX"),
        Some("setct-CredReqTBSX"),
        &[0x67, 0x2A, 0x00, 0x21],
    ),
    (
        Some("setct-CredResData"),
        Some("setct-CredResData"),
        &[0x67, 0x2A, 0x00, 0x22],
    ),
    (
        Some("setct-CredRevReqTBS"),
        Some("setct-CredRevReqTBS"),
        &[0x67, 0x2A, 0x00, 0x23],
    ),
    (
        Some("setct-CredRevReqTBSX"),
        Some("setct-CredRevReqTBSX"),
        &[0x67, 0x2A, 0x00, 0x24],
    ),
    (
        Some("setct-CredRevResData"),
        Some("setct-CredRevResData"),
        &[0x67, 0x2A, 0x00, 0x25],
    ),
    (
        Some("setct-PCertReqData"),
        Some("setct-PCertReqData"),
        &[0x67, 0x2A, 0x00, 0x26],
    ),
    (
        Some("setct-PCertResTBS"),
        Some("setct-PCertResTBS"),
        &[0x67, 0x2A, 0x00, 0x27],
    ),
    (
        Some("setct-BatchAdminReqData"),
        Some("setct-BatchAdminReqData"),
        &[0x67, 0x2A, 0x00, 0x28],
    ),
    (
        Some("setct-BatchAdminResData"),
        Some("setct-BatchAdminResData"),
        &[0x67, 0x2A, 0x00, 0x29],
    ),
    (
        Some("setct-CardCInitResTBS"),
        Some("setct-CardCInitResTBS"),
        &[0x67, 0x2A, 0x00, 0x2A],
    ),
    (
        Some("setct-MeAqCInitResTBS"),
        Some("setct-MeAqCInitResTBS"),
        &[0x67, 0x2A, 0x00, 0x2B],
    ),
    (
        Some("setct-RegFormResTBS"),
        Some("setct-RegFormResTBS"),
        &[0x67, 0x2A, 0x00, 0x2C],
    ),
    (
        Some("setct-CertReqData"),
        Some("setct-CertReqData"),
        &[0x67, 0x2A, 0x00, 0x2D],
    ),
    (
        Some("setct-CertReqTBS"),
        Some("setct-CertReqTBS"),
        &[0x67, 0x2A, 0x00, 0x2E],
    ),
    (
        Some("setct-CertResData"),
        Some("setct-CertResData"),
        &[0x67, 0x2A, 0x00, 0x2F],
    ),
    (
        Some("setct-CertInqReqTBS"),
        Some("setct-CertInqReqTBS"),
        &[0x67, 0x2A, 0x00, 0x30],
    ),
    (
        Some("setct-ErrorTBS"),
        Some("setct-ErrorTBS"),
        &[0x67, 0x2A, 0x00, 0x31],
    ),
    (
        Some("setct-PIDualSignedTBE"),
        Some("setct-PIDualSignedTBE"),
        &[0x67, 0x2A, 0x00, 0x32],
    ),
    (
        Some("setct-PIUnsignedTBE"),
        Some("setct-PIUnsignedTBE"),
        &[0x67, 0x2A, 0x00, 0x33],
    ),
    (
        Some("setct-AuthReqTBE"),
        Some("setct-AuthReqTBE"),
        &[0x67, 0x2A, 0x00, 0x34],
    ),
    (
        Some("setct-AuthResTBE"),
        Some("setct-AuthResTBE"),
        &[0x67, 0x2A, 0x00, 0x35],
    ),
    (
        Some("setct-AuthResTBEX"),
        Some("setct-AuthResTBEX"),
        &[0x67, 0x2A, 0x00, 0x36],
    ),
    (
        Some("setct-AuthTokenTBE"),
        Some("setct-AuthTokenTBE"),
        &[0x67, 0x2A, 0x00, 0x37],
    ),
    (
        Some("setct-CapTokenTBE"),
        Some("setct-CapTokenTBE"),
        &[0x67, 0x2A, 0x00, 0x38],
    ),
    (
        Some("setct-CapTokenTBEX"),
        Some("setct-CapTokenTBEX"),
        &[0x67, 0x2A, 0x00, 0x39],
    ),
    (
        Some("setct-AcqCardCodeMsgTBE"),
        Some("setct-AcqCardCodeMsgTBE"),
        &[0x67, 0x2A, 0x00, 0x3A],
    ),
    (
        Some("setct-AuthRevReqTBE"),
        Some("setct-AuthRevReqTBE"),
        &[0x67, 0x2A, 0x00, 0x3B],
    ),
    (
        Some("setct-AuthRevResTBE"),
        Some("setct-AuthRevResTBE"),
        &[0x67, 0x2A, 0x00, 0x3C],
    ),
    (
        Some("setct-AuthRevResTBEB"),
        Some("setct-AuthRevResTBEB"),
        &[0x67, 0x2A, 0x00, 0x3D],
    ),
    (
        Some("setct-CapReqTBE"),
        Some("setct-CapReqTBE"),
        &[0x67, 0x2A, 0x00, 0x3E],
    ),
    (
        Some("setct-CapReqTBEX"),
        Some("setct-CapReqTBEX"),
        &[0x67, 0x2A, 0x00, 0x3F],
    ),
    (
        Some("setct-CapResTBE"),
        Some("setct-CapResTBE"),
        &[0x67, 0x2A, 0x00, 0x40],
    ),
    (
        Some("setct-CapRevReqTBE"),
        Some("setct-CapRevReqTBE"),
        &[0x67, 0x2A, 0x00, 0x41],
    ),
    (
        Some("setct-CapRevReqTBEX"),
        Some("setct-CapRevReqTBEX"),
        &[0x67, 0x2A, 0x00, 0x42],
    ),
    (
        Some("setct-CapRevResTBE"),
        Some("setct-CapRevResTBE"),
        &[0x67, 0x2A, 0x00, 0x43],
    ),
    (
        Some("setct-CredReqTBE"),
        Some("setct-CredReqTBE"),
        &[0x67, 0x2A, 0x00, 0x44],
    ),
    (
        Some("setct-CredReqTBEX"),
        Some("setct-CredReqTBEX"),
        &[0x67, 0x2A, 0x00, 0x45],
    ),
    (
        Some("setct-CredResTBE"),
        Some("setct-CredResTBE"),
        &[0x67, 0x2A, 0x00, 0x46],
    ),
    (
        Some("setct-CredRevReqTBE"),
        Some("setct-CredRevReqTBE"),
        &[0x67, 0x2A, 0x00, 0x47],
    ),
    (
        Some("setct-CredRevReqTBEX"),
        Some("setct-CredRevReqTBEX"),
        &[0x67, 0x2A, 0x00, 0x48],
    ),
    (
        Some("setct-CredRevResTBE"),
        Some("setct-CredRevResTBE"),
        &[0x67, 0x2A, 0x00, 0x49],
    ),
    (
        Some("setct-BatchAdminReqTBE"),
        Some("setct-BatchAdminReqTBE"),
        &[0x67, 0x2A, 0x00, 0x4A],
    ),
    (
        Some("setct-BatchAdminResTBE"),
        Some("setct-BatchAdminResTBE"),
        &[0x67, 0x2A, 0x00, 0x4B],
    ),
    (
        Some("setct-RegFormReqTBE"),
        Some("setct-RegFormReqTBE"),
        &[0x67, 0x2A, 0x00, 0x4C],
    ),
    (
        Some("setct-CertReqTBE"),
        Some("setct-CertReqTBE"),
        &[0x67, 0x2A, 0x00, 0x4D],
    ),
    (
        Some("setct-CertReqTBEX"),
        Some("setct-CertReqTBEX"),
        &[0x67, 0x2A, 0x00, 0x4E],
    ),
    (
        Some("setct-CertResTBE"),
        Some("setct-CertResTBE"),
        &[0x67, 0x2A, 0x00, 0x4F],
    ),
    (
        Some("setct-CRLNotificationTBS"),
        Some("setct-CRLNotificationTBS"),
        &[0x67, 0x2A, 0x00, 0x50],
    ),
    (
        Some("setct-CRLNotificationResTBS"),
        Some("setct-CRLNotificationResTBS"),
        &[0x67, 0x2A, 0x00, 0x51],
    ),
    (
        Some("setct-BCIDistributionTBS"),
        Some("setct-BCIDistributionTBS"),
        &[0x67, 0x2A, 0x00, 0x52],
    ),
    (
        Some("setext-genCrypt"),
        Some("generic cryptogram"),
        &[0x67, 0x2A, 0x01, 0x01],
    ),
    (
        Some("setext-miAuth"),
        Some("merchant initiated auth"),
        &[0x67, 0x2A, 0x01, 0x03],
    ),
    (
        Some("setext-pinSecure"),
        Some("setext-pinSecure"),
        &[0x67, 0x2A, 0x01, 0x04],
    ),
    (
        Some("setext-pinAny"),
        Some("setext-pinAny"),
        &[0x67, 0x2A, 0x01, 0x05],
    ),
    (
        Some("setext-track2"),
        Some("setext-track2"),
        &[0x67, 0x2A, 0x01, 0x07],
    ),
    (
        Some("setext-cv"),
        Some("additional verification"),
        &[0x67, 0x2A, 0x01, 0x08],
    ),
    (
        Some("set-policy-root"),
        Some("set-policy-root"),
        &[0x67, 0x2A, 0x05, 0x00],
    ),
    (
        Some("setCext-hashedRoot"),
        Some("setCext-hashedRoot"),
        &[0x67, 0x2A, 0x07, 0x00],
    ),
    (
        Some("setCext-certType"),
        Some("setCext-certType"),
        &[0x67, 0x2A, 0x07, 0x01],
    ),
    (
        Some("setCext-merchData"),
        Some("setCext-merchData"),
        &[0x67, 0x2A, 0x07, 0x02],
    ),
    (
        Some("setCext-cCertRequired"),
        Some("setCext-cCertRequired"),
        &[0x67, 0x2A, 0x07, 0x03],
    ),
    (
        Some("setCext-tunneling"),
        Some("setCext-tunneling"),
        &[0x67, 0x2A, 0x07, 0x04],
    ),
    (
        Some("setCext-setExt"),
        Some("setCext-setExt"),
        &[0x67, 0x2A, 0x07, 0x05],
    ),
    (
        Some("setCext-setQualf"),
        Some("setCext-setQualf"),
        &[0x67, 0x2A, 0x07, 0x06],
    ),
    (
        Some("setCext-PGWYcapabilities"),
        Some("setCext-PGWYcapabilities"),
        &[0x67, 0x2A, 0x07, 0x07],
    ),
    (
        Some("setCext-TokenIdentifier"),
        Some("setCext-TokenIdentifier"),
        &[0x67, 0x2A, 0x07, 0x08],
    ),
    (
        Some("setCext-Track2Data"),
        Some("setCext-Track2Data"),
        &[0x67, 0x2A, 0x07, 0x09],
    ),
    (
        Some("setCext-TokenType"),
        Some("setCext-TokenType"),
        &[0x67, 0x2A, 0x07, 0x0A],
    ),
    (
        Some("setCext-IssuerCapabilities"),
        Some("setCext-IssuerCapabilities"),
        &[0x67, 0x2A, 0x07, 0x0B],
    ),
    (
        Some("setAttr-Cert"),
        Some("setAttr-Cert"),
        &[0x67, 0x2A, 0x03, 0x00],
    ),
    (
        Some("setAttr-PGWYcap"),
        Some("payment gateway capabilities"),
        &[0x67, 0x2A, 0x03, 0x01],
    ),
    (
        Some("setAttr-TokenType"),
        Some("setAttr-TokenType"),
        &[0x67, 0x2A, 0x03, 0x02],
    ),
    (
        Some("setAttr-IssCap"),
        Some("issuer capabilities"),
        &[0x67, 0x2A, 0x03, 0x03],
    ),
    (
        Some("set-rootKeyThumb"),
        Some("set-rootKeyThumb"),
        &[0x67, 0x2A, 0x03, 0x00, 0x00],
    ),
    (
        Some("set-addPolicy"),
        Some("set-addPolicy"),
        &[0x67, 0x2A, 0x03, 0x00, 0x01],
    ),
    (
        Some("setAttr-Token-EMV"),
        Some("setAttr-Token-EMV"),
        &[0x67, 0x2A, 0x03, 0x02, 0x01],
    ),
    (
        Some("setAttr-Token-B0Prime"),
        Some("setAttr-Token-B0Prime"),
        &[0x67, 0x2A, 0x03, 0x02, 0x02],
    ),
    (
        Some("setAttr-IssCap-CVM"),
        Some("setAttr-IssCap-CVM"),
        &[0x67, 0x2A, 0x03, 0x03, 0x03],
    ),
    (
        Some("setAttr-IssCap-T2"),
        Some("setAttr-IssCap-T2"),
        &[0x67, 0x2A, 0x03, 0x03, 0x04],
    ),
    (
        Some("setAttr-IssCap-Sig"),
        Some("setAttr-IssCap-Sig"),
        &[0x67, 0x2A, 0x03, 0x03, 0x05],
    ),
    (
        Some("setAttr-GenCryptgrm"),
        Some("generate cryptogram"),
        &[0x67, 0x2A, 0x03, 0x03, 0x03, 0x01],
    ),
    (
        Some("setAttr-T2Enc"),
        Some("encrypted track 2"),
        &[0x67, 0x2A, 0x03, 0x03, 0x04, 0x01],
    ),
    (
        Some("setAttr-T2cleartxt"),
        Some("cleartext track 2"),
        &[0x67, 0x2A, 0x03, 0x03, 0x04, 0x02],
    ),
    (
        Some("setAttr-TokICCsig"),
        Some("ICC or token signature"),
        &[0x67, 0x2A, 0x03, 0x03, 0x05, 0x01],
    ),
    (
        Some("setAttr-SecDevSig"),
        Some("secure device signature"),
        &[0x67, 0x2A, 0x03, 0x03, 0x05, 0x02],
    ),
    (
        Some("set-brand-IATA-ATA"),
        Some("set-brand-IATA-ATA"),
        &[0x67, 0x2A, 0x08, 0x01],
    ),
    (
        Some("set-brand-Diners"),
        Some("set-brand-Diners"),
        &[0x67, 0x2A, 0x08, 0x1E],
    ),
    (
        Some("set-brand-AmericanExpress"),
        Some("set-brand-AmericanExpress"),
        &[0x67, 0x2A, 0x08, 0x22],
    ),
    (
        Some("set-brand-JCB"),
        Some("set-brand-JCB"),
        &[0x67, 0x2A, 0x08, 0x23],
    ),
    (
        Some("set-brand-Visa"),
        Some("set-brand-Visa"),
        &[0x67, 0x2A, 0x08, 0x04],
    ),
    (
        Some("set-brand-MasterCard"),
        Some("set-brand-MasterCard"),
        &[0x67, 0x2A, 0x08, 0x05],
    ),
    (
        Some("set-brand-Novus"),
        Some("set-brand-Novus"),
        &[0x67, 0x2A, 0x08, 0xAE, 0x7B],
    ),
    (
        Some("DES-CDMF"),
        Some("des-cdmf"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x0A],
    ),
    (
        Some("rsaOAEPEncryptionSET"),
        Some("rsaOAEPEncryptionSET"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x06],
    ),
    (Some("ITU-T"), Some("itu-t"), &[]),
    (Some("JOINT-ISO-ITU-T"), Some("joint-iso-itu-t"), &[]),
    (
        Some("international-organizations"),
        Some("International Organizations"),
        &[0x67],
    ),
    (
        Some("msSmartcardLogin"),
        Some("Microsoft Smartcard Login"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x14, 0x02, 0x02],
    ),
    (
        Some("msUPN"),
        Some("Microsoft User Principal Name"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x14, 0x02, 0x03],
    ),
    (Some("AES-128-CFB1"), Some("aes-128-cfb1"), &[]),
    (Some("AES-192-CFB1"), Some("aes-192-cfb1"), &[]),
    (Some("AES-256-CFB1"), Some("aes-256-cfb1"), &[]),
    (Some("AES-128-CFB8"), Some("aes-128-cfb8"), &[]),
    (Some("AES-192-CFB8"), Some("aes-192-cfb8"), &[]),
    (Some("AES-256-CFB8"), Some("aes-256-cfb8"), &[]),
    (Some("DES-CFB1"), Some("des-cfb1"), &[]),
    (Some("DES-CFB8"), Some("des-cfb8"), &[]),
    (Some("DES-EDE3-CFB1"), Some("des-ede3-cfb1"), &[]),
    (Some("DES-EDE3-CFB8"), Some("des-ede3-cfb8"), &[]),
    (Some("street"), Some("streetAddress"), &[0x55, 0x04, 0x09]),
    (Some("postalCode"), Some("postalCode"), &[0x55, 0x04, 0x11]),
    (
        Some("id-ppl"),
        Some("id-ppl"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x15],
    ),
    (
        Some("proxyCertInfo"),
        Some("Proxy Certificate Information"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x0E],
    ),
    (
        Some("id-ppl-anyLanguage"),
        Some("Any language"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x15, 0x00],
    ),
    (
        Some("id-ppl-inheritAll"),
        Some("Inherit all"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x15, 0x01],
    ),
    (
        Some("nameConstraints"),
        Some("X509v3 Name Constraints"),
        &[0x55, 0x1D, 0x1E],
    ),
    (
        Some("id-ppl-independent"),
        Some("Independent"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x15, 0x02],
    ),
    (
        Some("RSA-SHA256"),
        Some("sha256WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B],
    ),
    (
        Some("RSA-SHA384"),
        Some("sha384WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C],
    ),
    (
        Some("RSA-SHA512"),
        Some("sha512WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0D],
    ),
    (
        Some("RSA-SHA224"),
        Some("sha224WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0E],
    ),
    (
        Some("SHA256"),
        Some("sha256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
    ),
    (
        Some("SHA384"),
        Some("sha384"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02],
    ),
    (
        Some("SHA512"),
        Some("sha512"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03],
    ),
    (
        Some("SHA224"),
        Some("sha224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04],
    ),
    (
        Some("identified-organization"),
        Some("identified-organization"),
        &[0x2B],
    ),
    (
        Some("certicom-arc"),
        Some("certicom-arc"),
        &[0x2B, 0x81, 0x04],
    ),
    (Some("wap"), Some("wap"), &[0x67, 0x2B]),
    (Some("wap-wsg"), Some("wap-wsg"), &[0x67, 0x2B, 0x01]),
    (
        Some("id-characteristic-two-basis"),
        Some("id-characteristic-two-basis"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x01, 0x02, 0x03],
    ),
    (
        Some("onBasis"),
        Some("onBasis"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x01, 0x02, 0x03, 0x01],
    ),
    (
        Some("tpBasis"),
        Some("tpBasis"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x01, 0x02, 0x03, 0x02],
    ),
    (
        Some("ppBasis"),
        Some("ppBasis"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x01, 0x02, 0x03, 0x03],
    ),
    (
        Some("c2pnb163v1"),
        Some("c2pnb163v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x01],
    ),
    (
        Some("c2pnb163v2"),
        Some("c2pnb163v2"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x02],
    ),
    (
        Some("c2pnb163v3"),
        Some("c2pnb163v3"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x03],
    ),
    (
        Some("c2pnb176v1"),
        Some("c2pnb176v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x04],
    ),
    (
        Some("c2tnb191v1"),
        Some("c2tnb191v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x05],
    ),
    (
        Some("c2tnb191v2"),
        Some("c2tnb191v2"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x06],
    ),
    (
        Some("c2tnb191v3"),
        Some("c2tnb191v3"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x07],
    ),
    (
        Some("c2onb191v4"),
        Some("c2onb191v4"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x08],
    ),
    (
        Some("c2onb191v5"),
        Some("c2onb191v5"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x09],
    ),
    (
        Some("c2pnb208w1"),
        Some("c2pnb208w1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x0A],
    ),
    (
        Some("c2tnb239v1"),
        Some("c2tnb239v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x0B],
    ),
    (
        Some("c2tnb239v2"),
        Some("c2tnb239v2"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x0C],
    ),
    (
        Some("c2tnb239v3"),
        Some("c2tnb239v3"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x0D],
    ),
    (
        Some("c2onb239v4"),
        Some("c2onb239v4"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x0E],
    ),
    (
        Some("c2onb239v5"),
        Some("c2onb239v5"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x0F],
    ),
    (
        Some("c2pnb272w1"),
        Some("c2pnb272w1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x10],
    ),
    (
        Some("c2pnb304w1"),
        Some("c2pnb304w1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x11],
    ),
    (
        Some("c2tnb359v1"),
        Some("c2tnb359v1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x12],
    ),
    (
        Some("c2pnb368w1"),
        Some("c2pnb368w1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x13],
    ),
    (
        Some("c2tnb431r1"),
        Some("c2tnb431r1"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x00, 0x14],
    ),
    (
        Some("secp112r1"),
        Some("secp112r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x06],
    ),
    (
        Some("secp112r2"),
        Some("secp112r2"),
        &[0x2B, 0x81, 0x04, 0x00, 0x07],
    ),
    (
        Some("secp128r1"),
        Some("secp128r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x1C],
    ),
    (
        Some("secp128r2"),
        Some("secp128r2"),
        &[0x2B, 0x81, 0x04, 0x00, 0x1D],
    ),
    (
        Some("secp160k1"),
        Some("secp160k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x09],
    ),
    (
        Some("secp160r1"),
        Some("secp160r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x08],
    ),
    (
        Some("secp160r2"),
        Some("secp160r2"),
        &[0x2B, 0x81, 0x04, 0x00, 0x1E],
    ),
    (
        Some("secp192k1"),
        Some("secp192k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x1F],
    ),
    (
        Some("secp224k1"),
        Some("secp224k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x20],
    ),
    (
        Some("secp224r1"),
        Some("secp224r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x21],
    ),
    (
        Some("secp256k1"),
        Some("secp256k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x0A],
    ),
    (
        Some("secp384r1"),
        Some("secp384r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x22],
    ),
    (
        Some("secp521r1"),
        Some("secp521r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x23],
    ),
    (
        Some("sect113r1"),
        Some("sect113r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x04],
    ),
    (
        Some("sect113r2"),
        Some("sect113r2"),
        &[0x2B, 0x81, 0x04, 0x00, 0x05],
    ),
    (
        Some("sect131r1"),
        Some("sect131r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x16],
    ),
    (
        Some("sect131r2"),
        Some("sect131r2"),
        &[0x2B, 0x81, 0x04, 0x00, 0x17],
    ),
    (
        Some("sect163k1"),
        Some("sect163k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x01],
    ),
    (
        Some("sect163r1"),
        Some("sect163r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x02],
    ),
    (
        Some("sect163r2"),
        Some("sect163r2"),
        &[0x2B, 0x81, 0x04, 0x00, 0x0F],
    ),
    (
        Some("sect193r1"),
        Some("sect193r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x18],
    ),
    (
        Some("sect193r2"),
        Some("sect193r2"),
        &[0x2B, 0x81, 0x04, 0x00, 0x19],
    ),
    (
        Some("sect233k1"),
        Some("sect233k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x1A],
    ),
    (
        Some("sect233r1"),
        Some("sect233r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x1B],
    ),
    (
        Some("sect239k1"),
        Some("sect239k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x03],
    ),
    (
        Some("sect283k1"),
        Some("sect283k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x10],
    ),
    (
        Some("sect283r1"),
        Some("sect283r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x11],
    ),
    (
        Some("sect409k1"),
        Some("sect409k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x24],
    ),
    (
        Some("sect409r1"),
        Some("sect409r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x25],
    ),
    (
        Some("sect571k1"),
        Some("sect571k1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x26],
    ),
    (
        Some("sect571r1"),
        Some("sect571r1"),
        &[0x2B, 0x81, 0x04, 0x00, 0x27],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls1"),
        Some("wap-wsg-idm-ecid-wtls1"),
        &[0x67, 0x2B, 0x01, 0x04, 0x01],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls3"),
        Some("wap-wsg-idm-ecid-wtls3"),
        &[0x67, 0x2B, 0x01, 0x04, 0x03],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls4"),
        Some("wap-wsg-idm-ecid-wtls4"),
        &[0x67, 0x2B, 0x01, 0x04, 0x04],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls5"),
        Some("wap-wsg-idm-ecid-wtls5"),
        &[0x67, 0x2B, 0x01, 0x04, 0x05],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls6"),
        Some("wap-wsg-idm-ecid-wtls6"),
        &[0x67, 0x2B, 0x01, 0x04, 0x06],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls7"),
        Some("wap-wsg-idm-ecid-wtls7"),
        &[0x67, 0x2B, 0x01, 0x04, 0x07],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls8"),
        Some("wap-wsg-idm-ecid-wtls8"),
        &[0x67, 0x2B, 0x01, 0x04, 0x08],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls9"),
        Some("wap-wsg-idm-ecid-wtls9"),
        &[0x67, 0x2B, 0x01, 0x04, 0x09],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls10"),
        Some("wap-wsg-idm-ecid-wtls10"),
        &[0x67, 0x2B, 0x01, 0x04, 0x0A],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls11"),
        Some("wap-wsg-idm-ecid-wtls11"),
        &[0x67, 0x2B, 0x01, 0x04, 0x0B],
    ),
    (
        Some("wap-wsg-idm-ecid-wtls12"),
        Some("wap-wsg-idm-ecid-wtls12"),
        &[0x67, 0x2B, 0x01, 0x04, 0x0C],
    ),
    (
        Some("anyPolicy"),
        Some("X509v3 Any Policy"),
        &[0x55, 0x1D, 0x20, 0x00],
    ),
    (
        Some("policyMappings"),
        Some("X509v3 Policy Mappings"),
        &[0x55, 0x1D, 0x21],
    ),
    (
        Some("inhibitAnyPolicy"),
        Some("X509v3 Inhibit Any Policy"),
        &[0x55, 0x1D, 0x36],
    ),
    (Some("Oakley-EC2N-3"), Some("ipsec3"), &[]),
    (Some("Oakley-EC2N-4"), Some("ipsec4"), &[]),
    (
        Some("CAMELLIA-128-CBC"),
        Some("camellia-128-cbc"),
        &[
            0x2A, 0x83, 0x08, 0x8C, 0x9A, 0x4B, 0x3D, 0x01, 0x01, 0x01, 0x02,
        ],
    ),
    (
        Some("CAMELLIA-192-CBC"),
        Some("camellia-192-cbc"),
        &[
            0x2A, 0x83, 0x08, 0x8C, 0x9A, 0x4B, 0x3D, 0x01, 0x01, 0x01, 0x03,
        ],
    ),
    (
        Some("CAMELLIA-256-CBC"),
        Some("camellia-256-cbc"),
        &[
            0x2A, 0x83, 0x08, 0x8C, 0x9A, 0x4B, 0x3D, 0x01, 0x01, 0x01, 0x04,
        ],
    ),
    (
        Some("CAMELLIA-128-ECB"),
        Some("camellia-128-ecb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x01],
    ),
    (
        Some("CAMELLIA-192-ECB"),
        Some("camellia-192-ecb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x15],
    ),
    (
        Some("CAMELLIA-256-ECB"),
        Some("camellia-256-ecb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x29],
    ),
    (
        Some("CAMELLIA-128-CFB"),
        Some("camellia-128-cfb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x04],
    ),
    (
        Some("CAMELLIA-192-CFB"),
        Some("camellia-192-cfb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x18],
    ),
    (
        Some("CAMELLIA-256-CFB"),
        Some("camellia-256-cfb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x2C],
    ),
    (Some("CAMELLIA-128-CFB1"), Some("camellia-128-cfb1"), &[]),
    (Some("CAMELLIA-192-CFB1"), Some("camellia-192-cfb1"), &[]),
    (Some("CAMELLIA-256-CFB1"), Some("camellia-256-cfb1"), &[]),
    (Some("CAMELLIA-128-CFB8"), Some("camellia-128-cfb8"), &[]),
    (Some("CAMELLIA-192-CFB8"), Some("camellia-192-cfb8"), &[]),
    (Some("CAMELLIA-256-CFB8"), Some("camellia-256-cfb8"), &[]),
    (
        Some("CAMELLIA-128-OFB"),
        Some("camellia-128-ofb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x03],
    ),
    (
        Some("CAMELLIA-192-OFB"),
        Some("camellia-192-ofb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x17],
    ),
    (
        Some("CAMELLIA-256-OFB"),
        Some("camellia-256-ofb"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x2B],
    ),
    (
        Some("subjectDirectoryAttributes"),
        Some("X509v3 Subject Directory Attributes"),
        &[0x55, 0x1D, 0x09],
    ),
    (
        Some("issuingDistributionPoint"),
        Some("X509v3 Issuing Distribution Point"),
        &[0x55, 0x1D, 0x1C],
    ),
    (
        Some("certificateIssuer"),
        Some("X509v3 Certificate Issuer"),
        &[0x55, 0x1D, 0x1D],
    ),
    (None, None, &[]),
    (
        Some("KISA"),
        Some("kisa"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x44],
    ),
    (None, None, &[]),
    (None, None, &[]),
    (
        Some("SEED-ECB"),
        Some("seed-ecb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x44, 0x01, 0x03],
    ),
    (
        Some("SEED-CBC"),
        Some("seed-cbc"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x44, 0x01, 0x04],
    ),
    (
        Some("SEED-OFB"),
        Some("seed-ofb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x44, 0x01, 0x06],
    ),
    (
        Some("SEED-CFB"),
        Some("seed-cfb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x44, 0x01, 0x05],
    ),
    (
        Some("HMAC-MD5"),
        Some("hmac-md5"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x08, 0x01, 0x01],
    ),
    (
        Some("HMAC-SHA1"),
        Some("hmac-sha1"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x08, 0x01, 0x02],
    ),
    (
        Some("id-PasswordBasedMAC"),
        Some("password based MAC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF6, 0x7D, 0x07, 0x42, 0x0D],
    ),
    (
        Some("id-DHBasedMac"),
        Some("Diffie-Hellman based MAC"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF6, 0x7D, 0x07, 0x42, 0x1E],
    ),
    (
        Some("id-it-suppLangTags"),
        Some("id-it-suppLangTags"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x10],
    ),
    (
        Some("caRepository"),
        Some("CA Repository"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x05],
    ),
    (
        Some("id-smime-ct-compressedData"),
        Some("id-smime-ct-compressedData"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x09,
        ],
    ),
    (
        Some("id-ct-asciiTextWithCRLF"),
        Some("id-ct-asciiTextWithCRLF"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x1B,
        ],
    ),
    (
        Some("id-aes128-wrap"),
        Some("id-aes128-wrap"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x05],
    ),
    (
        Some("id-aes192-wrap"),
        Some("id-aes192-wrap"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x19],
    ),
    (
        Some("id-aes256-wrap"),
        Some("id-aes256-wrap"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2D],
    ),
    (
        Some("ecdsa-with-Recommended"),
        Some("ecdsa-with-Recommended"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x02],
    ),
    (
        Some("ecdsa-with-Specified"),
        Some("ecdsa-with-Specified"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03],
    ),
    (
        Some("ecdsa-with-SHA224"),
        Some("ecdsa-with-SHA224"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x01],
    ),
    (
        Some("ecdsa-with-SHA256"),
        Some("ecdsa-with-SHA256"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02],
    ),
    (
        Some("ecdsa-with-SHA384"),
        Some("ecdsa-with-SHA384"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03],
    ),
    (
        Some("ecdsa-with-SHA512"),
        Some("ecdsa-with-SHA512"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04],
    ),
    (
        Some("hmacWithMD5"),
        Some("hmacWithMD5"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x06],
    ),
    (
        Some("hmacWithSHA224"),
        Some("hmacWithSHA224"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x08],
    ),
    (
        Some("hmacWithSHA256"),
        Some("hmacWithSHA256"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x09],
    ),
    (
        Some("hmacWithSHA384"),
        Some("hmacWithSHA384"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x0A],
    ),
    (
        Some("hmacWithSHA512"),
        Some("hmacWithSHA512"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x0B],
    ),
    (
        Some("dsa_with_SHA224"),
        Some("dsa_with_SHA224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x01],
    ),
    (
        Some("dsa_with_SHA256"),
        Some("dsa_with_SHA256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x02],
    ),
    (
        Some("whirlpool"),
        Some("whirlpool"),
        &[0x28, 0xCF, 0x06, 0x03, 0x00, 0x37],
    ),
    (
        Some("cryptopro"),
        Some("cryptopro"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02],
    ),
    (
        Some("cryptocom"),
        Some("cryptocom"),
        &[0x2A, 0x85, 0x03, 0x02, 0x09],
    ),
    (
        Some("id-GostR3411-94-with-GostR3410-2001"),
        Some("GOST R 34.11-94 with GOST R 34.10-2001"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x03],
    ),
    (
        Some("id-GostR3411-94-with-GostR3410-94"),
        Some("GOST R 34.11-94 with GOST R 34.10-94"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x04],
    ),
    (
        Some("md_gost94"),
        Some("GOST R 34.11-94"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x09],
    ),
    (
        Some("id-HMACGostR3411-94"),
        Some("HMAC GOST 34.11-94"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x0A],
    ),
    (
        Some("gost2001"),
        Some("GOST R 34.10-2001"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x13],
    ),
    (
        Some("gost94"),
        Some("GOST R 34.10-94"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x14],
    ),
    (
        Some("gost89"),
        Some("GOST 28147-89"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x15],
    ),
    (Some("gost89-cnt"), Some("gost89-cnt"), &[]),
    (
        Some("gost-mac"),
        Some("GOST 28147-89 MAC"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x16],
    ),
    (
        Some("prf-gostr3411-94"),
        Some("GOST R 34.11-94 PRF"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x17],
    ),
    (
        Some("id-GostR3410-2001DH"),
        Some("GOST R 34.10-2001 DH"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x62],
    ),
    (
        Some("id-GostR3410-94DH"),
        Some("GOST R 34.10-94 DH"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x63],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-KeyMeshing"),
        Some("id-Gost28147-89-CryptoPro-KeyMeshing"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x0E, 0x01],
    ),
    (
        Some("id-Gost28147-89-None-KeyMeshing"),
        Some("id-Gost28147-89-None-KeyMeshing"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x0E, 0x00],
    ),
    (
        Some("id-GostR3411-94-TestParamSet"),
        Some("id-GostR3411-94-TestParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1E, 0x00],
    ),
    (
        Some("id-GostR3411-94-CryptoProParamSet"),
        Some("id-GostR3411-94-CryptoProParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1E, 0x01],
    ),
    (
        Some("id-Gost28147-89-TestParamSet"),
        Some("id-Gost28147-89-TestParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x00],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-A-ParamSet"),
        Some("id-Gost28147-89-CryptoPro-A-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x01],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-B-ParamSet"),
        Some("id-Gost28147-89-CryptoPro-B-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x02],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-C-ParamSet"),
        Some("id-Gost28147-89-CryptoPro-C-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x03],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-D-ParamSet"),
        Some("id-Gost28147-89-CryptoPro-D-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x04],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-Oscar-1-1-ParamSet"),
        Some("id-Gost28147-89-CryptoPro-Oscar-1-1-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x05],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-Oscar-1-0-ParamSet"),
        Some("id-Gost28147-89-CryptoPro-Oscar-1-0-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x06],
    ),
    (
        Some("id-Gost28147-89-CryptoPro-RIC-1-ParamSet"),
        Some("id-Gost28147-89-CryptoPro-RIC-1-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x1F, 0x07],
    ),
    (
        Some("id-GostR3410-94-TestParamSet"),
        Some("id-GostR3410-94-TestParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x20, 0x00],
    ),
    (
        Some("id-GostR3410-94-CryptoPro-A-ParamSet"),
        Some("id-GostR3410-94-CryptoPro-A-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x20, 0x02],
    ),
    (
        Some("id-GostR3410-94-CryptoPro-B-ParamSet"),
        Some("id-GostR3410-94-CryptoPro-B-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x20, 0x03],
    ),
    (
        Some("id-GostR3410-94-CryptoPro-C-ParamSet"),
        Some("id-GostR3410-94-CryptoPro-C-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x20, 0x04],
    ),
    (
        Some("id-GostR3410-94-CryptoPro-D-ParamSet"),
        Some("id-GostR3410-94-CryptoPro-D-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x20, 0x05],
    ),
    (
        Some("id-GostR3410-94-CryptoPro-XchA-ParamSet"),
        Some("id-GostR3410-94-CryptoPro-XchA-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x21, 0x01],
    ),
    (
        Some("id-GostR3410-94-CryptoPro-XchB-ParamSet"),
        Some("id-GostR3410-94-CryptoPro-XchB-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x21, 0x02],
    ),
    (
        Some("id-GostR3410-94-CryptoPro-XchC-ParamSet"),
        Some("id-GostR3410-94-CryptoPro-XchC-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x21, 0x03],
    ),
    (
        Some("id-GostR3410-2001-TestParamSet"),
        Some("id-GostR3410-2001-TestParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x23, 0x00],
    ),
    (
        Some("id-GostR3410-2001-CryptoPro-A-ParamSet"),
        Some("id-GostR3410-2001-CryptoPro-A-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x23, 0x01],
    ),
    (
        Some("id-GostR3410-2001-CryptoPro-B-ParamSet"),
        Some("id-GostR3410-2001-CryptoPro-B-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x23, 0x02],
    ),
    (
        Some("id-GostR3410-2001-CryptoPro-C-ParamSet"),
        Some("id-GostR3410-2001-CryptoPro-C-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x23, 0x03],
    ),
    (
        Some("id-GostR3410-2001-CryptoPro-XchA-ParamSet"),
        Some("id-GostR3410-2001-CryptoPro-XchA-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x24, 0x00],
    ),
    (
        Some("id-GostR3410-2001-CryptoPro-XchB-ParamSet"),
        Some("id-GostR3410-2001-CryptoPro-XchB-ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x24, 0x01],
    ),
    (
        Some("id-GostR3410-94-a"),
        Some("id-GostR3410-94-a"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x14, 0x01],
    ),
    (
        Some("id-GostR3410-94-aBis"),
        Some("id-GostR3410-94-aBis"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x14, 0x02],
    ),
    (
        Some("id-GostR3410-94-b"),
        Some("id-GostR3410-94-b"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x14, 0x03],
    ),
    (
        Some("id-GostR3410-94-bBis"),
        Some("id-GostR3410-94-bBis"),
        &[0x2A, 0x85, 0x03, 0x02, 0x02, 0x14, 0x04],
    ),
    (
        Some("id-Gost28147-89-cc"),
        Some("GOST 28147-89 Cryptocom ParamSet"),
        &[0x2A, 0x85, 0x03, 0x02, 0x09, 0x01, 0x06, 0x01],
    ),
    (
        Some("gost94cc"),
        Some("GOST 34.10-94 Cryptocom"),
        &[0x2A, 0x85, 0x03, 0x02, 0x09, 0x01, 0x05, 0x03],
    ),
    (
        Some("gost2001cc"),
        Some("GOST 34.10-2001 Cryptocom"),
        &[0x2A, 0x85, 0x03, 0x02, 0x09, 0x01, 0x05, 0x04],
    ),
    (
        Some("id-GostR3411-94-with-GostR3410-94-cc"),
        Some("GOST R 34.11-94 with GOST R 34.10-94 Cryptocom"),
        &[0x2A, 0x85, 0x03, 0x02, 0x09, 0x01, 0x03, 0x03],
    ),
    (
        Some("id-GostR3411-94-with-GostR3410-2001-cc"),
        Some("GOST R 34.11-94 with GOST R 34.10-2001 Cryptocom"),
        &[0x2A, 0x85, 0x03, 0x02, 0x09, 0x01, 0x03, 0x04],
    ),
    (
        Some("id-GostR3410-2001-ParamSet-cc"),
        Some("GOST R 3410-2001 Parameter Set Cryptocom"),
        &[0x2A, 0x85, 0x03, 0x02, 0x09, 0x01, 0x08, 0x01],
    ),
    (Some("HMAC"), Some("hmac"), &[]),
    (
        Some("LocalKeySet"),
        Some("Microsoft Local Key set"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x11, 0x02],
    ),
    (
        Some("freshestCRL"),
        Some("X509v3 Freshest CRL"),
        &[0x55, 0x1D, 0x2E],
    ),
    (
        Some("id-on-permanentIdentifier"),
        Some("Permanent Identifier"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x03],
    ),
    (
        Some("searchGuide"),
        Some("searchGuide"),
        &[0x55, 0x04, 0x0E],
    ),
    (
        Some("businessCategory"),
        Some("businessCategory"),
        &[0x55, 0x04, 0x0F],
    ),
    (
        Some("postalAddress"),
        Some("postalAddress"),
        &[0x55, 0x04, 0x10],
    ),
    (
        Some("postOfficeBox"),
        Some("postOfficeBox"),
        &[0x55, 0x04, 0x12],
    ),
    (
        Some("physicalDeliveryOfficeName"),
        Some("physicalDeliveryOfficeName"),
        &[0x55, 0x04, 0x13],
    ),
    (
        Some("telephoneNumber"),
        Some("telephoneNumber"),
        &[0x55, 0x04, 0x14],
    ),
    (
        Some("telexNumber"),
        Some("telexNumber"),
        &[0x55, 0x04, 0x15],
    ),
    (
        Some("teletexTerminalIdentifier"),
        Some("teletexTerminalIdentifier"),
        &[0x55, 0x04, 0x16],
    ),
    (
        Some("facsimileTelephoneNumber"),
        Some("facsimileTelephoneNumber"),
        &[0x55, 0x04, 0x17],
    ),
    (
        Some("x121Address"),
        Some("x121Address"),
        &[0x55, 0x04, 0x18],
    ),
    (
        Some("internationaliSDNNumber"),
        Some("internationaliSDNNumber"),
        &[0x55, 0x04, 0x19],
    ),
    (
        Some("registeredAddress"),
        Some("registeredAddress"),
        &[0x55, 0x04, 0x1A],
    ),
    (
        Some("destinationIndicator"),
        Some("destinationIndicator"),
        &[0x55, 0x04, 0x1B],
    ),
    (
        Some("preferredDeliveryMethod"),
        Some("preferredDeliveryMethod"),
        &[0x55, 0x04, 0x1C],
    ),
    (
        Some("presentationAddress"),
        Some("presentationAddress"),
        &[0x55, 0x04, 0x1D],
    ),
    (
        Some("supportedApplicationContext"),
        Some("supportedApplicationContext"),
        &[0x55, 0x04, 0x1E],
    ),
    (Some("member"), Some("member"), &[0x55, 0x04, 0x1F]),
    (Some("owner"), Some("owner"), &[0x55, 0x04, 0x20]),
    (
        Some("roleOccupant"),
        Some("roleOccupant"),
        &[0x55, 0x04, 0x21],
    ),
    (Some("seeAlso"), Some("seeAlso"), &[0x55, 0x04, 0x22]),
    (
        Some("userPassword"),
        Some("userPassword"),
        &[0x55, 0x04, 0x23],
    ),
    (
        Some("userCertificate"),
        Some("userCertificate"),
        &[0x55, 0x04, 0x24],
    ),
    (
        Some("cACertificate"),
        Some("cACertificate"),
        &[0x55, 0x04, 0x25],
    ),
    (
        Some("authorityRevocationList"),
        Some("authorityRevocationList"),
        &[0x55, 0x04, 0x26],
    ),
    (
        Some("certificateRevocationList"),
        Some("certificateRevocationList"),
        &[0x55, 0x04, 0x27],
    ),
    (
        Some("crossCertificatePair"),
        Some("crossCertificatePair"),
        &[0x55, 0x04, 0x28],
    ),
    (
        Some("enhancedSearchGuide"),
        Some("enhancedSearchGuide"),
        &[0x55, 0x04, 0x2F],
    ),
    (
        Some("protocolInformation"),
        Some("protocolInformation"),
        &[0x55, 0x04, 0x30],
    ),
    (
        Some("distinguishedName"),
        Some("distinguishedName"),
        &[0x55, 0x04, 0x31],
    ),
    (
        Some("uniqueMember"),
        Some("uniqueMember"),
        &[0x55, 0x04, 0x32],
    ),
    (
        Some("houseIdentifier"),
        Some("houseIdentifier"),
        &[0x55, 0x04, 0x33],
    ),
    (
        Some("supportedAlgorithms"),
        Some("supportedAlgorithms"),
        &[0x55, 0x04, 0x34],
    ),
    (
        Some("deltaRevocationList"),
        Some("deltaRevocationList"),
        &[0x55, 0x04, 0x35],
    ),
    (Some("dmdName"), Some("dmdName"), &[0x55, 0x04, 0x36]),
    (
        Some("id-alg-PWRI-KEK"),
        Some("id-alg-PWRI-KEK"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x03, 0x09,
        ],
    ),
    (Some("CMAC"), Some("cmac"), &[]),
    (
        Some("id-aes128-GCM"),
        Some("aes-128-gcm"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x06],
    ),
    (
        Some("id-aes128-CCM"),
        Some("aes-128-ccm"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x07],
    ),
    (
        Some("id-aes128-wrap-pad"),
        Some("id-aes128-wrap-pad"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x08],
    ),
    (
        Some("id-aes192-GCM"),
        Some("aes-192-gcm"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x1A],
    ),
    (
        Some("id-aes192-CCM"),
        Some("aes-192-ccm"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x1B],
    ),
    (
        Some("id-aes192-wrap-pad"),
        Some("id-aes192-wrap-pad"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x1C],
    ),
    (
        Some("id-aes256-GCM"),
        Some("aes-256-gcm"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2E],
    ),
    (
        Some("id-aes256-CCM"),
        Some("aes-256-ccm"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2F],
    ),
    (
        Some("id-aes256-wrap-pad"),
        Some("id-aes256-wrap-pad"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x30],
    ),
    (Some("AES-128-CTR"), Some("aes-128-ctr"), &[]),
    (Some("AES-192-CTR"), Some("aes-192-ctr"), &[]),
    (Some("AES-256-CTR"), Some("aes-256-ctr"), &[]),
    (
        Some("id-camellia128-wrap"),
        Some("id-camellia128-wrap"),
        &[
            0x2A, 0x83, 0x08, 0x8C, 0x9A, 0x4B, 0x3D, 0x01, 0x01, 0x03, 0x02,
        ],
    ),
    (
        Some("id-camellia192-wrap"),
        Some("id-camellia192-wrap"),
        &[
            0x2A, 0x83, 0x08, 0x8C, 0x9A, 0x4B, 0x3D, 0x01, 0x01, 0x03, 0x03,
        ],
    ),
    (
        Some("id-camellia256-wrap"),
        Some("id-camellia256-wrap"),
        &[
            0x2A, 0x83, 0x08, 0x8C, 0x9A, 0x4B, 0x3D, 0x01, 0x01, 0x03, 0x04,
        ],
    ),
    (
        Some("anyExtendedKeyUsage"),
        Some("Any Extended Key Usage"),
        &[0x55, 0x1D, 0x25, 0x00],
    ),
    (
        Some("MGF1"),
        Some("mgf1"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x08],
    ),
    (
        Some("RSASSA-PSS"),
        Some("rsassaPss"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0A],
    ),
    (
        Some("AES-128-XTS"),
        Some("aes-128-xts"),
        &[0x2B, 0x6F, 0x02, 0x8C, 0x53, 0x00, 0x01, 0x01],
    ),
    (
        Some("AES-256-XTS"),
        Some("aes-256-xts"),
        &[0x2B, 0x6F, 0x02, 0x8C, 0x53, 0x00, 0x01, 0x02],
    ),
    (Some("RC4-HMAC-MD5"), Some("rc4-hmac-md5"), &[]),
    (
        Some("AES-128-CBC-HMAC-SHA1"),
        Some("aes-128-cbc-hmac-sha1"),
        &[],
    ),
    (
        Some("AES-192-CBC-HMAC-SHA1"),
        Some("aes-192-cbc-hmac-sha1"),
        &[],
    ),
    (
        Some("AES-256-CBC-HMAC-SHA1"),
        Some("aes-256-cbc-hmac-sha1"),
        &[],
    ),
    (
        Some("RSAES-OAEP"),
        Some("rsaesOaep"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x07],
    ),
    (
        Some("dhpublicnumber"),
        Some("X9.42 DH"),
        &[0x2A, 0x86, 0x48, 0xCE, 0x3E, 0x02, 0x01],
    ),
    (
        Some("brainpoolP160r1"),
        Some("brainpoolP160r1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x01],
    ),
    (
        Some("brainpoolP160t1"),
        Some("brainpoolP160t1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x02],
    ),
    (
        Some("brainpoolP192r1"),
        Some("brainpoolP192r1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x03],
    ),
    (
        Some("brainpoolP192t1"),
        Some("brainpoolP192t1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x04],
    ),
    (
        Some("brainpoolP224r1"),
        Some("brainpoolP224r1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x05],
    ),
    (
        Some("brainpoolP224t1"),
        Some("brainpoolP224t1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x06],
    ),
    (
        Some("brainpoolP256r1"),
        Some("brainpoolP256r1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x07],
    ),
    (
        Some("brainpoolP256t1"),
        Some("brainpoolP256t1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x08],
    ),
    (
        Some("brainpoolP320r1"),
        Some("brainpoolP320r1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x09],
    ),
    (
        Some("brainpoolP320t1"),
        Some("brainpoolP320t1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0A],
    ),
    (
        Some("brainpoolP384r1"),
        Some("brainpoolP384r1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0B],
    ),
    (
        Some("brainpoolP384t1"),
        Some("brainpoolP384t1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0C],
    ),
    (
        Some("brainpoolP512r1"),
        Some("brainpoolP512r1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0D],
    ),
    (
        Some("brainpoolP512t1"),
        Some("brainpoolP512t1"),
        &[0x2B, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0E],
    ),
    (
        Some("PSPECIFIED"),
        Some("pSpecified"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x09],
    ),
    (
        Some("dhSinglePass-stdDH-sha1kdf-scheme"),
        Some("dhSinglePass-stdDH-sha1kdf-scheme"),
        &[0x2B, 0x81, 0x05, 0x10, 0x86, 0x48, 0x3F, 0x00, 0x02],
    ),
    (
        Some("dhSinglePass-stdDH-sha224kdf-scheme"),
        Some("dhSinglePass-stdDH-sha224kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0B, 0x00],
    ),
    (
        Some("dhSinglePass-stdDH-sha256kdf-scheme"),
        Some("dhSinglePass-stdDH-sha256kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0B, 0x01],
    ),
    (
        Some("dhSinglePass-stdDH-sha384kdf-scheme"),
        Some("dhSinglePass-stdDH-sha384kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0B, 0x02],
    ),
    (
        Some("dhSinglePass-stdDH-sha512kdf-scheme"),
        Some("dhSinglePass-stdDH-sha512kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0B, 0x03],
    ),
    (
        Some("dhSinglePass-cofactorDH-sha1kdf-scheme"),
        Some("dhSinglePass-cofactorDH-sha1kdf-scheme"),
        &[0x2B, 0x81, 0x05, 0x10, 0x86, 0x48, 0x3F, 0x00, 0x03],
    ),
    (
        Some("dhSinglePass-cofactorDH-sha224kdf-scheme"),
        Some("dhSinglePass-cofactorDH-sha224kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0E, 0x00],
    ),
    (
        Some("dhSinglePass-cofactorDH-sha256kdf-scheme"),
        Some("dhSinglePass-cofactorDH-sha256kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0E, 0x01],
    ),
    (
        Some("dhSinglePass-cofactorDH-sha384kdf-scheme"),
        Some("dhSinglePass-cofactorDH-sha384kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0E, 0x02],
    ),
    (
        Some("dhSinglePass-cofactorDH-sha512kdf-scheme"),
        Some("dhSinglePass-cofactorDH-sha512kdf-scheme"),
        &[0x2B, 0x81, 0x04, 0x01, 0x0E, 0x03],
    ),
    (Some("dh-std-kdf"), Some("dh-std-kdf"), &[]),
    (Some("dh-cofactor-kdf"), Some("dh-cofactor-kdf"), &[]),
    (
        Some("AES-128-CBC-HMAC-SHA256"),
        Some("aes-128-cbc-hmac-sha256"),
        &[],
    ),
    (
        Some("AES-192-CBC-HMAC-SHA256"),
        Some("aes-192-cbc-hmac-sha256"),
        &[],
    ),
    (
        Some("AES-256-CBC-HMAC-SHA256"),
        Some("aes-256-cbc-hmac-sha256"),
        &[],
    ),
    (
        Some("ct_precert_scts"),
        Some("CT Precertificate SCTs"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0xD6, 0x79, 0x02, 0x04, 0x02],
    ),
    (
        Some("ct_precert_poison"),
        Some("CT Precertificate Poison"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0xD6, 0x79, 0x02, 0x04, 0x03],
    ),
    (
        Some("ct_precert_signer"),
        Some("CT Precertificate Signer"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0xD6, 0x79, 0x02, 0x04, 0x04],
    ),
    (
        Some("ct_cert_scts"),
        Some("CT Certificate SCTs"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0xD6, 0x79, 0x02, 0x04, 0x05],
    ),
    (
        Some("jurisdictionL"),
        Some("jurisdictionLocalityName"),
        &[
            0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x3C, 0x02, 0x01, 0x01,
        ],
    ),
    (
        Some("jurisdictionST"),
        Some("jurisdictionStateOrProvinceName"),
        &[
            0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x3C, 0x02, 0x01, 0x02,
        ],
    ),
    (
        Some("jurisdictionC"),
        Some("jurisdictionCountryName"),
        &[
            0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x3C, 0x02, 0x01, 0x03,
        ],
    ),
    (Some("AES-128-OCB"), Some("aes-128-ocb"), &[]),
    (Some("AES-192-OCB"), Some("aes-192-ocb"), &[]),
    (Some("AES-256-OCB"), Some("aes-256-ocb"), &[]),
    (
        Some("CAMELLIA-128-GCM"),
        Some("camellia-128-gcm"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x06],
    ),
    (
        Some("CAMELLIA-128-CCM"),
        Some("camellia-128-ccm"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x07],
    ),
    (
        Some("CAMELLIA-128-CTR"),
        Some("camellia-128-ctr"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x09],
    ),
    (
        Some("CAMELLIA-128-CMAC"),
        Some("camellia-128-cmac"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x0A],
    ),
    (
        Some("CAMELLIA-192-GCM"),
        Some("camellia-192-gcm"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x1A],
    ),
    (
        Some("CAMELLIA-192-CCM"),
        Some("camellia-192-ccm"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x1B],
    ),
    (
        Some("CAMELLIA-192-CTR"),
        Some("camellia-192-ctr"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x1D],
    ),
    (
        Some("CAMELLIA-192-CMAC"),
        Some("camellia-192-cmac"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x1E],
    ),
    (
        Some("CAMELLIA-256-GCM"),
        Some("camellia-256-gcm"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x2E],
    ),
    (
        Some("CAMELLIA-256-CCM"),
        Some("camellia-256-ccm"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x2F],
    ),
    (
        Some("CAMELLIA-256-CTR"),
        Some("camellia-256-ctr"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x31],
    ),
    (
        Some("CAMELLIA-256-CMAC"),
        Some("camellia-256-cmac"),
        &[0x03, 0xA2, 0x31, 0x05, 0x03, 0x01, 0x09, 0x32],
    ),
    (
        Some("id-scrypt"),
        Some("scrypt"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0xDA, 0x47, 0x04, 0x0B],
    ),
    (
        Some("id-tc26"),
        Some("id-tc26"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01],
    ),
    (Some("gost89-cnt-12"), Some("gost89-cnt-12"), &[]),
    (Some("gost-mac-12"), Some("gost-mac-12"), &[]),
    (
        Some("id-tc26-algorithms"),
        Some("id-tc26-algorithms"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01],
    ),
    (
        Some("id-tc26-sign"),
        Some("id-tc26-sign"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x01],
    ),
    (
        Some("gost2012_256"),
        Some("GOST R 34.10-2012 with 256 bit modulus"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x01, 0x01],
    ),
    (
        Some("gost2012_512"),
        Some("GOST R 34.10-2012 with 512 bit modulus"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x01, 0x02],
    ),
    (
        Some("id-tc26-digest"),
        Some("id-tc26-digest"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x02],
    ),
    (
        Some("md_gost12_256"),
        Some("GOST R 34.11-2012 with 256 bit hash"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x02, 0x02],
    ),
    (
        Some("md_gost12_512"),
        Some("GOST R 34.11-2012 with 512 bit hash"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x02, 0x03],
    ),
    (
        Some("id-tc26-signwithdigest"),
        Some("id-tc26-signwithdigest"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x03],
    ),
    (
        Some("id-tc26-signwithdigest-gost3410-2012-256"),
        Some("GOST R 34.10-2012 with GOST R 34.11-2012 (256 bit)"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x03, 0x02],
    ),
    (
        Some("id-tc26-signwithdigest-gost3410-2012-512"),
        Some("GOST R 34.10-2012 with GOST R 34.11-2012 (512 bit)"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x03, 0x03],
    ),
    (
        Some("id-tc26-mac"),
        Some("id-tc26-mac"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x04],
    ),
    (
        Some("id-tc26-hmac-gost-3411-2012-256"),
        Some("HMAC GOST 34.11-2012 256 bit"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x04, 0x01],
    ),
    (
        Some("id-tc26-hmac-gost-3411-2012-512"),
        Some("HMAC GOST 34.11-2012 512 bit"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x04, 0x02],
    ),
    (
        Some("id-tc26-cipher"),
        Some("id-tc26-cipher"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x05],
    ),
    (
        Some("id-tc26-agreement"),
        Some("id-tc26-agreement"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x06],
    ),
    (
        Some("id-tc26-agreement-gost-3410-2012-256"),
        Some("id-tc26-agreement-gost-3410-2012-256"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x06, 0x01],
    ),
    (
        Some("id-tc26-agreement-gost-3410-2012-512"),
        Some("id-tc26-agreement-gost-3410-2012-512"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x06, 0x02],
    ),
    (
        Some("id-tc26-constants"),
        Some("id-tc26-constants"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02],
    ),
    (
        Some("id-tc26-sign-constants"),
        Some("id-tc26-sign-constants"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01],
    ),
    (
        Some("id-tc26-gost-3410-2012-512-constants"),
        Some("id-tc26-gost-3410-2012-512-constants"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x02],
    ),
    (
        Some("id-tc26-gost-3410-2012-512-paramSetTest"),
        Some("GOST R 34.10-2012 (512 bit) testing parameter set"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x02, 0x00],
    ),
    (
        Some("id-tc26-gost-3410-2012-512-paramSetA"),
        Some("GOST R 34.10-2012 (512 bit) ParamSet A"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x02, 0x01],
    ),
    (
        Some("id-tc26-gost-3410-2012-512-paramSetB"),
        Some("GOST R 34.10-2012 (512 bit) ParamSet B"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x02, 0x02],
    ),
    (
        Some("id-tc26-digest-constants"),
        Some("id-tc26-digest-constants"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x02],
    ),
    (
        Some("id-tc26-cipher-constants"),
        Some("id-tc26-cipher-constants"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x05],
    ),
    (
        Some("id-tc26-gost-28147-constants"),
        Some("id-tc26-gost-28147-constants"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x05, 0x01],
    ),
    (
        Some("id-tc26-gost-28147-param-Z"),
        Some("GOST 28147-89 TC26 parameter set"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x05, 0x01, 0x01],
    ),
    (
        Some("INN"),
        Some("INN"),
        &[0x2A, 0x85, 0x03, 0x03, 0x81, 0x03, 0x01, 0x01],
    ),
    (Some("OGRN"), Some("OGRN"), &[0x2A, 0x85, 0x03, 0x64, 0x01]),
    (
        Some("SNILS"),
        Some("SNILS"),
        &[0x2A, 0x85, 0x03, 0x64, 0x03],
    ),
    (
        Some("subjectSignTool"),
        Some("Signing Tool of Subject"),
        &[0x2A, 0x85, 0x03, 0x64, 0x6F],
    ),
    (
        Some("issuerSignTool"),
        Some("Signing Tool of Issuer"),
        &[0x2A, 0x85, 0x03, 0x64, 0x70],
    ),
    (Some("gost89-cbc"), Some("gost89-cbc"), &[]),
    (Some("gost89-ecb"), Some("gost89-ecb"), &[]),
    (Some("gost89-ctr"), Some("gost89-ctr"), &[]),
    (Some("kuznyechik-ecb"), Some("kuznyechik-ecb"), &[]),
    (Some("kuznyechik-ctr"), Some("kuznyechik-ctr"), &[]),
    (Some("kuznyechik-ofb"), Some("kuznyechik-ofb"), &[]),
    (Some("kuznyechik-cbc"), Some("kuznyechik-cbc"), &[]),
    (Some("kuznyechik-cfb"), Some("kuznyechik-cfb"), &[]),
    (Some("kuznyechik-mac"), Some("kuznyechik-mac"), &[]),
    (Some("ChaCha20-Poly1305"), Some("chacha20-poly1305"), &[]),
    (Some("ChaCha20"), Some("chacha20"), &[]),
    (
        Some("tlsfeature"),
        Some("TLS Feature"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x18],
    ),
    (Some("TLS1-PRF"), Some("tls1-prf"), &[]),
    (
        Some("ipsecIKE"),
        Some("ipsec Internet Key Exchange"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x11],
    ),
    (
        Some("capwapAC"),
        Some("Ctrl/provision WAP Access"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x12],
    ),
    (
        Some("capwapWTP"),
        Some("Ctrl/Provision WAP Termination"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x13],
    ),
    (
        Some("secureShellClient"),
        Some("SSH Client"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x15],
    ),
    (
        Some("secureShellServer"),
        Some("SSH Server"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x16],
    ),
    (
        Some("sendRouter"),
        Some("Send Router"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x17],
    ),
    (
        Some("sendProxiedRouter"),
        Some("Send Proxied Router"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x18],
    ),
    (
        Some("sendOwner"),
        Some("Send Owner"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x19],
    ),
    (
        Some("sendProxiedOwner"),
        Some("Send Proxied Owner"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x1A],
    ),
    (
        Some("id-pkinit"),
        Some("id-pkinit"),
        &[0x2B, 0x06, 0x01, 0x05, 0x02, 0x03],
    ),
    (
        Some("pkInitClientAuth"),
        Some("PKINIT Client Auth"),
        &[0x2B, 0x06, 0x01, 0x05, 0x02, 0x03, 0x04],
    ),
    (
        Some("pkInitKDC"),
        Some("Signing KDC Response"),
        &[0x2B, 0x06, 0x01, 0x05, 0x02, 0x03, 0x05],
    ),
    (Some("X25519"), Some("X25519"), &[0x2B, 0x65, 0x6E]),
    (Some("X448"), Some("X448"), &[0x2B, 0x65, 0x6F]),
    (Some("HKDF"), Some("hkdf"), &[]),
    (Some("KxRSA"), Some("kx-rsa"), &[]),
    (Some("KxECDHE"), Some("kx-ecdhe"), &[]),
    (Some("KxDHE"), Some("kx-dhe"), &[]),
    (Some("KxECDHE-PSK"), Some("kx-ecdhe-psk"), &[]),
    (Some("KxDHE-PSK"), Some("kx-dhe-psk"), &[]),
    (Some("KxRSA_PSK"), Some("kx-rsa-psk"), &[]),
    (Some("KxPSK"), Some("kx-psk"), &[]),
    (Some("KxSRP"), Some("kx-srp"), &[]),
    (Some("KxGOST"), Some("kx-gost"), &[]),
    (Some("AuthRSA"), Some("auth-rsa"), &[]),
    (Some("AuthECDSA"), Some("auth-ecdsa"), &[]),
    (Some("AuthPSK"), Some("auth-psk"), &[]),
    (Some("AuthDSS"), Some("auth-dss"), &[]),
    (Some("AuthGOST01"), Some("auth-gost01"), &[]),
    (Some("AuthGOST12"), Some("auth-gost12"), &[]),
    (Some("AuthSRP"), Some("auth-srp"), &[]),
    (Some("AuthNULL"), Some("auth-null"), &[]),
    (None, None, &[]),
    (None, None, &[]),
    (
        Some("BLAKE2b512"),
        Some("blake2b512"),
        &[
            0x2B, 0x06, 0x01, 0x04, 0x01, 0x8D, 0x3A, 0x0C, 0x02, 0x01, 0x10,
        ],
    ),
    (
        Some("BLAKE2s256"),
        Some("blake2s256"),
        &[
            0x2B, 0x06, 0x01, 0x04, 0x01, 0x8D, 0x3A, 0x0C, 0x02, 0x02, 0x08,
        ],
    ),
    (
        Some("id-smime-ct-contentCollection"),
        Some("id-smime-ct-contentCollection"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x13,
        ],
    ),
    (
        Some("id-smime-ct-authEnvelopedData"),
        Some("id-smime-ct-authEnvelopedData"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x17,
        ],
    ),
    (
        Some("id-ct-xml"),
        Some("id-ct-xml"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x1C,
        ],
    ),
    (Some("Poly1305"), Some("poly1305"), &[]),
    (Some("SipHash"), Some("siphash"), &[]),
    (Some("KxANY"), Some("kx-any"), &[]),
    (Some("AuthANY"), Some("auth-any"), &[]),
    (
        Some("ARIA-128-ECB"),
        Some("aria-128-ecb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x01],
    ),
    (
        Some("ARIA-128-CBC"),
        Some("aria-128-cbc"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x02],
    ),
    (
        Some("ARIA-128-CFB"),
        Some("aria-128-cfb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x03],
    ),
    (
        Some("ARIA-128-OFB"),
        Some("aria-128-ofb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x04],
    ),
    (
        Some("ARIA-128-CTR"),
        Some("aria-128-ctr"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x05],
    ),
    (
        Some("ARIA-192-ECB"),
        Some("aria-192-ecb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x06],
    ),
    (
        Some("ARIA-192-CBC"),
        Some("aria-192-cbc"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x07],
    ),
    (
        Some("ARIA-192-CFB"),
        Some("aria-192-cfb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x08],
    ),
    (
        Some("ARIA-192-OFB"),
        Some("aria-192-ofb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x09],
    ),
    (
        Some("ARIA-192-CTR"),
        Some("aria-192-ctr"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x0A],
    ),
    (
        Some("ARIA-256-ECB"),
        Some("aria-256-ecb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x0B],
    ),
    (
        Some("ARIA-256-CBC"),
        Some("aria-256-cbc"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x0C],
    ),
    (
        Some("ARIA-256-CFB"),
        Some("aria-256-cfb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x0D],
    ),
    (
        Some("ARIA-256-OFB"),
        Some("aria-256-ofb"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x0E],
    ),
    (
        Some("ARIA-256-CTR"),
        Some("aria-256-ctr"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x0F],
    ),
    (Some("ARIA-128-CFB1"), Some("aria-128-cfb1"), &[]),
    (Some("ARIA-192-CFB1"), Some("aria-192-cfb1"), &[]),
    (Some("ARIA-256-CFB1"), Some("aria-256-cfb1"), &[]),
    (Some("ARIA-128-CFB8"), Some("aria-128-cfb8"), &[]),
    (Some("ARIA-192-CFB8"), Some("aria-192-cfb8"), &[]),
    (Some("ARIA-256-CFB8"), Some("aria-256-cfb8"), &[]),
    (
        Some("id-smime-aa-signingCertificateV2"),
        Some("id-smime-aa-signingCertificateV2"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x2F,
        ],
    ),
    (Some("ED25519"), Some("ED25519"), &[0x2B, 0x65, 0x70]),
    (Some("ED448"), Some("ED448"), &[0x2B, 0x65, 0x71]),
    (
        Some("organizationIdentifier"),
        Some("organizationIdentifier"),
        &[0x55, 0x04, 0x61],
    ),
    (Some("c3"), Some("countryCode3c"), &[0x55, 0x04, 0x62]),
    (Some("n3"), Some("countryCode3n"), &[0x55, 0x04, 0x63]),
    (Some("dnsName"), Some("dnsName"), &[0x55, 0x04, 0x64]),
    (
        Some("x509ExtAdmission"),
        Some("Professional Information or basis for Admission"),
        &[0x2B, 0x24, 0x08, 0x03, 0x03],
    ),
    (
        Some("SHA512-224"),
        Some("sha512-224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x05],
    ),
    (
        Some("SHA512-256"),
        Some("sha512-256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x06],
    ),
    (
        Some("SHA3-224"),
        Some("sha3-224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x07],
    ),
    (
        Some("SHA3-256"),
        Some("sha3-256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x08],
    ),
    (
        Some("SHA3-384"),
        Some("sha3-384"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x09],
    ),
    (
        Some("SHA3-512"),
        Some("sha3-512"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x0A],
    ),
    (
        Some("SHAKE128"),
        Some("shake128"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x0B],
    ),
    (
        Some("SHAKE256"),
        Some("shake256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x0C],
    ),
    (
        Some("id-hmacWithSHA3-224"),
        Some("hmac-sha3-224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x0D],
    ),
    (
        Some("id-hmacWithSHA3-256"),
        Some("hmac-sha3-256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x0E],
    ),
    (
        Some("id-hmacWithSHA3-384"),
        Some("hmac-sha3-384"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x0F],
    ),
    (
        Some("id-hmacWithSHA3-512"),
        Some("hmac-sha3-512"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x10],
    ),
    (
        Some("id-dsa-with-sha384"),
        Some("dsa_with_SHA384"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x03],
    ),
    (
        Some("id-dsa-with-sha512"),
        Some("dsa_with_SHA512"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x04],
    ),
    (
        Some("id-dsa-with-sha3-224"),
        Some("dsa_with_SHA3-224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x05],
    ),
    (
        Some("id-dsa-with-sha3-256"),
        Some("dsa_with_SHA3-256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x06],
    ),
    (
        Some("id-dsa-with-sha3-384"),
        Some("dsa_with_SHA3-384"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x07],
    ),
    (
        Some("id-dsa-with-sha3-512"),
        Some("dsa_with_SHA3-512"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x08],
    ),
    (
        Some("id-ecdsa-with-sha3-224"),
        Some("ecdsa_with_SHA3-224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x09],
    ),
    (
        Some("id-ecdsa-with-sha3-256"),
        Some("ecdsa_with_SHA3-256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x0A],
    ),
    (
        Some("id-ecdsa-with-sha3-384"),
        Some("ecdsa_with_SHA3-384"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x0B],
    ),
    (
        Some("id-ecdsa-with-sha3-512"),
        Some("ecdsa_with_SHA3-512"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x0C],
    ),
    (
        Some("id-rsassa-pkcs1-v1_5-with-sha3-224"),
        Some("RSA-SHA3-224"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x0D],
    ),
    (
        Some("id-rsassa-pkcs1-v1_5-with-sha3-256"),
        Some("RSA-SHA3-256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x0E],
    ),
    (
        Some("id-rsassa-pkcs1-v1_5-with-sha3-384"),
        Some("RSA-SHA3-384"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x0F],
    ),
    (
        Some("id-rsassa-pkcs1-v1_5-with-sha3-512"),
        Some("RSA-SHA3-512"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x10],
    ),
    (
        Some("ARIA-128-CCM"),
        Some("aria-128-ccm"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x25],
    ),
    (
        Some("ARIA-192-CCM"),
        Some("aria-192-ccm"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x26],
    ),
    (
        Some("ARIA-256-CCM"),
        Some("aria-256-ccm"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x27],
    ),
    (
        Some("ARIA-128-GCM"),
        Some("aria-128-gcm"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x22],
    ),
    (
        Some("ARIA-192-GCM"),
        Some("aria-192-gcm"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x23],
    ),
    (
        Some("ARIA-256-GCM"),
        Some("aria-256-gcm"),
        &[0x2A, 0x83, 0x1A, 0x8C, 0x9A, 0x6E, 0x01, 0x01, 0x24],
    ),
    (Some("ffdhe2048"), Some("ffdhe2048"), &[]),
    (Some("ffdhe3072"), Some("ffdhe3072"), &[]),
    (Some("ffdhe4096"), Some("ffdhe4096"), &[]),
    (Some("ffdhe6144"), Some("ffdhe6144"), &[]),
    (Some("ffdhe8192"), Some("ffdhe8192"), &[]),
    (
        Some("cmcCA"),
        Some("CMC Certificate Authority"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x1B],
    ),
    (
        Some("cmcRA"),
        Some("CMC Registration Authority"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x1C],
    ),
    (
        Some("SM4-ECB"),
        Some("sm4-ecb"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x68, 0x01],
    ),
    (
        Some("SM4-CBC"),
        Some("sm4-cbc"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x68, 0x02],
    ),
    (
        Some("SM4-OFB"),
        Some("sm4-ofb"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x68, 0x03],
    ),
    (
        Some("SM4-CFB1"),
        Some("sm4-cfb1"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x68, 0x05],
    ),
    (
        Some("SM4-CFB"),
        Some("sm4-cfb"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x68, 0x04],
    ),
    (
        Some("SM4-CFB8"),
        Some("sm4-cfb8"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x68, 0x06],
    ),
    (
        Some("SM4-CTR"),
        Some("sm4-ctr"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x68, 0x07],
    ),
    (
        Some("ISO-CN"),
        Some("ISO CN Member Body"),
        &[0x2A, 0x81, 0x1C],
    ),
    (
        Some("oscca"),
        Some("oscca"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55],
    ),
    (
        Some("sm-scheme"),
        Some("sm-scheme"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01],
    ),
    (
        Some("SM3"),
        Some("sm3"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x83, 0x11],
    ),
    (
        Some("RSA-SM3"),
        Some("sm3WithRSAEncryption"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x83, 0x78],
    ),
    (
        Some("RSA-SHA512/224"),
        Some("sha512-224WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0F],
    ),
    (
        Some("RSA-SHA512/256"),
        Some("sha512-256WithRSAEncryption"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x10],
    ),
    (
        Some("id-tc26-gost-3410-2012-256-constants"),
        Some("id-tc26-gost-3410-2012-256-constants"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x01],
    ),
    (
        Some("id-tc26-gost-3410-2012-256-paramSetA"),
        Some("GOST R 34.10-2012 (256 bit) ParamSet A"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x01, 0x01],
    ),
    (
        Some("id-tc26-gost-3410-2012-512-paramSetC"),
        Some("GOST R 34.10-2012 (512 bit) ParamSet C"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x02, 0x03],
    ),
    (Some("ISO-UA"), Some("ISO-UA"), &[0x2A, 0x86, 0x24]),
    (
        Some("ua-pki"),
        Some("ua-pki"),
        &[0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01],
    ),
    (
        Some("dstu28147"),
        Some("DSTU Gost 28147-2009"),
        &[0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01],
    ),
    (
        Some("dstu28147-ofb"),
        Some("DSTU Gost 28147-2009 OFB mode"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x02,
        ],
    ),
    (
        Some("dstu28147-cfb"),
        Some("DSTU Gost 28147-2009 CFB mode"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x03,
        ],
    ),
    (
        Some("dstu28147-wrap"),
        Some("DSTU Gost 28147-2009 key wrap"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x05,
        ],
    ),
    (
        Some("hmacWithDstu34311"),
        Some("HMAC DSTU Gost 34311-95"),
        &[0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x01, 0x02],
    ),
    (
        Some("dstu34311"),
        Some("DSTU Gost 34311-95"),
        &[0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x02, 0x01],
    ),
    (
        Some("dstu4145le"),
        Some("DSTU 4145-2002 little endian"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01,
        ],
    ),
    (
        Some("dstu4145be"),
        Some("DSTU 4145-2002 big endian"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x01, 0x01,
        ],
    ),
    (
        Some("uacurve0"),
        Some("DSTU curve 0"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x00,
        ],
    ),
    (
        Some("uacurve1"),
        Some("DSTU curve 1"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x01,
        ],
    ),
    (
        Some("uacurve2"),
        Some("DSTU curve 2"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x02,
        ],
    ),
    (
        Some("uacurve3"),
        Some("DSTU curve 3"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x03,
        ],
    ),
    (
        Some("uacurve4"),
        Some("DSTU curve 4"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x04,
        ],
    ),
    (
        Some("uacurve5"),
        Some("DSTU curve 5"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x05,
        ],
    ),
    (
        Some("uacurve6"),
        Some("DSTU curve 6"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x06,
        ],
    ),
    (
        Some("uacurve7"),
        Some("DSTU curve 7"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x07,
        ],
    ),
    (
        Some("uacurve8"),
        Some("DSTU curve 8"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x08,
        ],
    ),
    (
        Some("uacurve9"),
        Some("DSTU curve 9"),
        &[
            0x2A, 0x86, 0x24, 0x02, 0x01, 0x01, 0x01, 0x01, 0x03, 0x01, 0x01, 0x02, 0x09,
        ],
    ),
    (Some("ieee"), Some("ieee"), &[0x2B, 0x6F]),
    (
        Some("ieee-siswg"),
        Some("IEEE Security in Storage Working Group"),
        &[0x2B, 0x6F, 0x02, 0x8C, 0x53],
    ),
    (
        Some("SM2"),
        Some("sm2"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x82, 0x2D],
    ),
    (
        Some("id-tc26-cipher-gostr3412-2015-magma"),
        Some("id-tc26-cipher-gostr3412-2015-magma"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x05, 0x01],
    ),
    (
        Some("magma-ctr-acpkm"),
        Some("magma-ctr-acpkm"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x05, 0x01, 0x01],
    ),
    (
        Some("magma-ctr-acpkm-omac"),
        Some("magma-ctr-acpkm-omac"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x05, 0x01, 0x02],
    ),
    (
        Some("id-tc26-cipher-gostr3412-2015-kuznyechik"),
        Some("id-tc26-cipher-gostr3412-2015-kuznyechik"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x05, 0x02],
    ),
    (
        Some("kuznyechik-ctr-acpkm"),
        Some("kuznyechik-ctr-acpkm"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x05, 0x02, 0x01],
    ),
    (
        Some("kuznyechik-ctr-acpkm-omac"),
        Some("kuznyechik-ctr-acpkm-omac"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x05, 0x02, 0x02],
    ),
    (
        Some("id-tc26-wrap"),
        Some("id-tc26-wrap"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x07],
    ),
    (
        Some("id-tc26-wrap-gostr3412-2015-magma"),
        Some("id-tc26-wrap-gostr3412-2015-magma"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x07, 0x01],
    ),
    (
        Some("magma-kexp15"),
        Some("magma-kexp15"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x07, 0x01, 0x01],
    ),
    (
        Some("id-tc26-wrap-gostr3412-2015-kuznyechik"),
        Some("id-tc26-wrap-gostr3412-2015-kuznyechik"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x07, 0x02],
    ),
    (
        Some("kuznyechik-kexp15"),
        Some("kuznyechik-kexp15"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x01, 0x07, 0x02, 0x01],
    ),
    (
        Some("id-tc26-gost-3410-2012-256-paramSetB"),
        Some("GOST R 34.10-2012 (256 bit) ParamSet B"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x01, 0x02],
    ),
    (
        Some("id-tc26-gost-3410-2012-256-paramSetC"),
        Some("GOST R 34.10-2012 (256 bit) ParamSet C"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x01, 0x03],
    ),
    (
        Some("id-tc26-gost-3410-2012-256-paramSetD"),
        Some("GOST R 34.10-2012 (256 bit) ParamSet D"),
        &[0x2A, 0x85, 0x03, 0x07, 0x01, 0x02, 0x01, 0x01, 0x04],
    ),
    (Some("magma-ecb"), Some("magma-ecb"), &[]),
    (Some("magma-ctr"), Some("magma-ctr"), &[]),
    (Some("magma-ofb"), Some("magma-ofb"), &[]),
    (Some("magma-cbc"), Some("magma-cbc"), &[]),
    (Some("magma-cfb"), Some("magma-cfb"), &[]),
    (Some("magma-mac"), Some("magma-mac"), &[]),
    (
        Some("hmacWithSHA512-224"),
        Some("hmacWithSHA512-224"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x0C],
    ),
    (
        Some("hmacWithSHA512-256"),
        Some("hmacWithSHA512-256"),
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02, 0x0D],
    ),
    (Some("GMAC"), Some("gmac"), &[0x28, 0xCC, 0x45, 0x03, 0x04]),
    (
        Some("KMAC128"),
        Some("kmac128"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x13],
    ),
    (
        Some("KMAC256"),
        Some("kmac256"),
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x14],
    ),
    (Some("AES-128-SIV"), Some("aes-128-siv"), &[]),
    (Some("AES-192-SIV"), Some("aes-192-siv"), &[]),
    (Some("AES-256-SIV"), Some("aes-256-siv"), &[]),
    (
        Some("BLAKE2BMAC"),
        Some("blake2bmac"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x8D, 0x3A, 0x0C, 0x02, 0x01],
    ),
    (
        Some("BLAKE2SMAC"),
        Some("blake2smac"),
        &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x8D, 0x3A, 0x0C, 0x02, 0x02],
    ),
    (Some("SSHKDF"), Some("sshkdf"), &[]),
    (
        Some("SM2-SM3"),
        Some("SM2-with-SM3"),
        &[0x2A, 0x81, 0x1C, 0xCF, 0x55, 0x01, 0x83, 0x75],
    ),
    (Some("SSKDF"), Some("sskdf"), &[]),
    (Some("X963KDF"), Some("x963kdf"), &[]),
    (Some("X942KDF"), Some("x942kdf"), &[]),
    (
        Some("id-on-SmtpUTF8Mailbox"),
        Some("Smtp UTF8 Mailbox"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x09],
    ),
    (
        Some("id-on-xmppAddr"),
        Some("XmppAddr"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x05],
    ),
    (
        Some("id-on-dnsSRV"),
        Some("SRVName"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x07],
    ),
    (
        Some("id-on-NAIRealm"),
        Some("NAIRealm"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x08],
    ),
    (Some("modp_1536"), Some("modp_1536"), &[]),
    (Some("modp_2048"), Some("modp_2048"), &[]),
    (Some("modp_3072"), Some("modp_3072"), &[]),
    (Some("modp_4096"), Some("modp_4096"), &[]),
    (Some("modp_6144"), Some("modp_6144"), &[]),
    (Some("modp_8192"), Some("modp_8192"), &[]),
    (Some("KxGOST18"), Some("kx-gost18"), &[]),
    (
        Some("cmcArchive"),
        Some("CMC Archive Server"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x1D],
    ),
    (
        Some("id-kp-bgpsec-router"),
        Some("BGPsec Router"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x1E],
    ),
    (
        Some("id-kp-BrandIndicatorforMessageIdentification"),
        Some("Brand Indicator for Message Identification"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x1F],
    ),
    (
        Some("cmKGA"),
        Some("Certificate Management Key Generation Authority"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x20],
    ),
    (
        Some("id-it-caCerts"),
        Some("id-it-caCerts"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x11],
    ),
    (
        Some("id-it-rootCaKeyUpdate"),
        Some("id-it-rootCaKeyUpdate"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x12],
    ),
    (
        Some("id-it-certReqTemplate"),
        Some("id-it-certReqTemplate"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x04, 0x13],
    ),
    (
        Some("OGRNIP"),
        Some("OGRNIP"),
        &[0x2A, 0x85, 0x03, 0x64, 0x05],
    ),
    (
        Some("classSignTool"),
        Some("Class of Signing Tool"),
        &[0x2A, 0x85, 0x03, 0x64, 0x71],
    ),
    (
        Some("classSignToolKC1"),
        Some("Class of Signing Tool KC1"),
        &[0x2A, 0x85, 0x03, 0x64, 0x71, 0x01],
    ),
    (
        Some("classSignToolKC2"),
        Some("Class of Signing Tool KC2"),
        &[0x2A, 0x85, 0x03, 0x64, 0x71, 0x02],
    ),
    (
        Some("classSignToolKC3"),
        Some("Class of Signing Tool KC3"),
        &[0x2A, 0x85, 0x03, 0x64, 0x71, 0x03],
    ),
    (
        Some("classSignToolKB1"),
        Some("Class of Signing Tool KB1"),
        &[0x2A, 0x85, 0x03, 0x64, 0x71, 0x04],
    ),
    (
        Some("classSignToolKB2"),
        Some("Class of Signing Tool KB2"),
        &[0x2A, 0x85, 0x03, 0x64, 0x71, 0x05],
    ),
    (
        Some("classSignToolKA1"),
        Some("Class of Signing Tool KA1"),
        &[0x2A, 0x85, 0x03, 0x64, 0x71, 0x06],
    ),
    (
        Some("id-ct-routeOriginAuthz"),
        Some("id-ct-routeOriginAuthz"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x18,
        ],
    ),
    (
        Some("id-ct-rpkiManifest"),
        Some("id-ct-rpkiManifest"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x1A,
        ],
    ),
    (
        Some("id-ct-rpkiGhostbusters"),
        Some("id-ct-rpkiGhostbusters"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x23,
        ],
    ),
    (
        Some("id-ct-resourceTaggedAttest"),
        Some("id-ct-resourceTaggedAttest"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x24,
        ],
    ),
    (
        Some("id-cp"),
        Some("id-cp"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0E],
    ),
    (
        Some("sbgp-ipAddrBlockv2"),
        Some("sbgp-ipAddrBlockv2"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x1C],
    ),
    (
        Some("sbgp-autonomousSysNumv2"),
        Some("sbgp-autonomousSysNumv2"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x1D],
    ),
    (
        Some("ipAddr-asNumber"),
        Some("ipAddr-asNumber"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0E, 0x02],
    ),
    (
        Some("ipAddr-asNumberv2"),
        Some("ipAddr-asNumberv2"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x0E, 0x03],
    ),
    (
        Some("rpkiManifest"),
        Some("RPKI Manifest"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x0A],
    ),
    (
        Some("signedObject"),
        Some("Signed Object"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x0B],
    ),
    (
        Some("rpkiNotify"),
        Some("RPKI Notify"),
        &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x0D],
    ),
    (
        Some("id-ct-geofeedCSVwithCRLF"),
        Some("id-ct-geofeedCSVwithCRLF"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x2F,
        ],
    ),
    (
        Some("id-ct-signedChecklist"),
        Some("id-ct-signedChecklist"),
        &[
            0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x30,
        ],
    ),
];

/// `sn_objs`: NIDs sorted by short name.
static SN: &[u16] = &[
    364, 419, 916, 948, 421, 650, 653, 904, 418, 958, 420, 1198, 913, 423, 917, 949, 425, 651, 654,
    905, 422, 959, 424, 1199, 427, 918, 950, 429, 652, 655, 906, 426, 960, 428, 1200, 914, 1066,
    1120, 1067, 1080, 1083, 1069, 1065, 1123, 1068, 1071, 1121, 1072, 1081, 1084, 1074, 1070, 1124,
    1073, 1076, 1122, 1077, 1082, 1085, 1079, 1075, 1125, 1078, 1064, 1049, 1047, 1050, 1051, 1053,
    1048, 1046, 1052, 91, 93, 92, 94, 1201, 1202, 1056, 1057, 14, 751, 962, 757, 760, 763, 964,
    963, 754, 961, 766, 752, 966, 758, 761, 764, 968, 967, 755, 965, 767, 753, 970, 759, 762, 765,
    972, 971, 756, 969, 768, 108, 110, 109, 111, 894, 13, 141, 417, 1019, 1018, 367, 391, 31, 643,
    30, 656, 657, 29, 32, 43, 60, 62, 33, 44, 61, 658, 659, 63, 45, 80, 380, 116, 66, 113, 70, 67,
    297, 1087, 1088, 1195, 99, 1036, 855, 780, 781, 381, 34, 35, 36, 46, 1004, 181, 1140, 1150,
    183, 645, 646, 773, 1196, 1197, 1063, 1039, 1041, 1038, 1040, 1045, 1218, 1043, 1037, 1042,
    1044, 15, 856, 3, 257, 4, 114, 95, 911, 388, 393, 404, 57, 366, 17, 178, 180, 1005, 1226, 379,
    18, 749, 750, 9, 168, 10, 169, 147, 146, 170, 148, 149, 68, 144, 145, 161, 69, 162, 127, 935,
    1061, 98, 166, 37, 39, 38, 40, 5, 97, 915, 120, 122, 121, 123, 117, 19, 7, 396, 8, 96, 104,
    119, 42, 65, 115, 671, 668, 669, 670, 1145, 1146, 1144, 919, 912, 777, 779, 776, 778, 41, 64,
    675, 672, 1096, 1097, 1098, 1099, 673, 674, 1094, 1095, 1100, 1101, 1172, 1204, 1143, 1134,
    1137, 1136, 1138, 1139, 1133, 1135, 188, 167, 100, 1006, 1203, 1205, 16, 143, 1062, 1021, 458,
    0, 1034, 1035, 11, 378, 12, 184, 1207, 1206, 185, 125, 478, 289, 287, 397, 288, 368, 446, 363,
    376, 405, 910, 746, 370, 484, 485, 501, 177, 90, 882, 87, 365, 285, 921, 922, 923, 924, 925,
    926, 927, 928, 929, 930, 931, 932, 933, 934, 494, 860, 691, 692, 697, 698, 684, 685, 686, 687,
    693, 699, 700, 702, 688, 689, 690, 694, 695, 696, 701, 703, 1090, 881, 483, 179, 785, 1023,
    1024, 443, 152, 677, 771, 89, 883, 54, 407, 1227, 1233, 1231, 1232, 1228, 1229, 1230, 395, 130,
    1222, 1219, 1131, 1132, 131, 50, 53, 153, 103, 88, 884, 806, 805, 954, 952, 951, 953, 500, 451,
    495, 434, 390, 140, 891, 107, 871, 947, 946, 28, 941, 942, 943, 944, 945, 936, 937, 938, 939,
    940, 920, 382, 887, 892, 174, 1092, 447, 471, 468, 472, 502, 449, 469, 470, 392, 452, 802, 803,
    1152, 1154, 1153, 1155, 1157, 1159, 1158, 791, 416, 793, 794, 795, 796, 792, 48, 132, 885, 389,
    384, 172, 56, 126, 372, 867, 462, 1126, 1127, 1128, 1129, 1130, 857, 453, 490, 156, 509, 815,
    976, 811, 851, 979, 980, 813, 1009, 814, 975, 1011, 1010, 812, 850, 1156, 797, 163, 798, 799,
    800, 801, 1193, 1194, 432, 430, 431, 433, 486, 473, 466, 889, 442, 783, 824, 825, 826, 827,
    819, 829, 828, 830, 820, 823, 849, 840, 841, 842, 843, 844, 854, 839, 817, 832, 833, 834, 835,
    836, 837, 838, 831, 845, 846, 847, 848, 818, 822, 821, 807, 853, 808, 852, 810, 782, 266, 355,
    354, 356, 399, 357, 358, 176, 896, 895, 788, 897, 899, 898, 789, 900, 902, 901, 790, 903, 262,
    893, 323, 326, 325, 324, 907, 908, 909, 268, 361, 362, 360, 81, 680, 263, 334, 346, 330, 336,
    335, 339, 338, 328, 329, 337, 344, 345, 343, 333, 341, 342, 340, 332, 327, 331, 1238, 787,
    1246, 1237, 1234, 1236, 1235, 1247, 1060, 1108, 1109, 1110, 1111, 1106, 1107, 408, 1112, 1113,
    1114, 1115, 508, 507, 1102, 1103, 1104, 1105, 260, 1223, 302, 298, 1225, 311, 303, 300, 310,
    308, 307, 312, 301, 309, 1224, 299, 305, 306, 784, 304, 128, 1221, 1220, 280, 274, 277, 284,
    273, 283, 275, 276, 282, 278, 279, 281, 264, 1211, 1208, 1210, 858, 347, 1209, 265, 352, 353,
    348, 351, 349, 175, 1031, 261, 258, 269, 271, 270, 272, 662, 664, 667, 665, 267, 359, 259, 164,
    165, 313, 316, 319, 318, 317, 320, 315, 314, 322, 321, 1116, 1117, 1118, 1119, 973, 512, 191,
    215, 218, 221, 240, 217, 222, 220, 232, 233, 238, 237, 234, 227, 231, 236, 230, 235, 226, 229,
    228, 219, 214, 216, 212, 213, 239, 223, 1086, 224, 225, 192, 243, 246, 247, 245, 241, 242, 244,
    193, 248, 190, 210, 211, 208, 207, 205, 1059, 786, 1058, 209, 206, 204, 195, 255, 256, 253,
    251, 252, 254, 189, 196, 197, 202, 203, 200, 201, 199, 198, 194, 250, 249, 974, 991, 992, 993,
    977, 990, 1001, 1176, 1173, 994, 981, 1000, 1002, 1003, 1147, 1148, 1184, 1185, 1186, 996, 998,
    999, 1149, 997, 988, 989, 987, 978, 995, 984, 985, 986, 1179, 1182, 1180, 676, 1170, 1171, 461,
    748, 101, 647, 869, 142, 1241, 1242, 294, 1022, 295, 296, 86, 1008, 770, 492, 957, 955, 956,
    150, 83, 1015, 1016, 1013, 1177, 1178, 1012, 1183, 1017, 1014, 477, 476, 157, 480, 1190, 1191,
    1188, 1174, 1175, 1187, 1181, 1192, 1189, 460, 493, 467, 982, 983, 809, 875, 182, 51, 383, 504,
    506, 505, 488, 1212, 1213, 1214, 1215, 1216, 1217, 136, 135, 134, 138, 171, 137, 648, 649,
    1091, 481, 173, 666, 369, 403, 72, 76, 74, 58, 79, 71, 78, 59, 75, 73, 139, 77, 681, 1089, 491,
    1141, 475, 876, 489, 374, 112, 499, 487, 464, 863, 437, 439, 438, 479, 456, 441, 444, 440, 455,
    445, 1032, 1033, 2, 186, 27, 187, 20, 21, 25, 26, 23, 24, 22, 151, 47, 401, 747, 862, 861, 661,
    683, 872, 873, 816, 406, 409, 410, 411, 412, 413, 414, 415, 385, 84, 886, 663, 510, 435, 286,
    457, 450, 870, 400, 877, 448, 463, 1243, 1245, 6, 644, 377, 1, 482, 155, 291, 1240, 290, 1239,
    292, 159, 859, 704, 705, 706, 707, 708, 709, 710, 711, 712, 713, 714, 715, 716, 154, 474, 717,
    718, 719, 720, 721, 722, 723, 724, 725, 726, 727, 728, 729, 730, 731, 732, 733, 734, 1025,
    1026, 386, 878, 394, 1029, 1030, 1028, 1027, 105, 129, 371, 625, 515, 518, 638, 637, 636, 639,
    641, 642, 640, 517, 513, 514, 516, 607, 624, 620, 631, 623, 628, 630, 629, 621, 635, 632, 633,
    634, 627, 626, 622, 619, 615, 616, 618, 617, 611, 609, 608, 610, 613, 614, 612, 540, 576, 570,
    534, 527, 571, 572, 535, 536, 528, 577, 541, 529, 542, 578, 579, 543, 573, 537, 600, 558, 592,
    559, 593, 599, 598, 580, 581, 544, 545, 546, 582, 583, 584, 547, 548, 549, 585, 538, 530, 574,
    575, 539, 560, 566, 563, 595, 596, 564, 565, 597, 586, 587, 550, 551, 552, 588, 589, 590, 553,
    554, 555, 591, 567, 526, 561, 522, 519, 521, 520, 556, 557, 523, 532, 524, 525, 568, 569, 531,
    533, 594, 562, 606, 601, 602, 604, 603, 605, 1244, 52, 454, 496, 1142, 387, 660, 85, 769, 398,
    82, 1007, 498, 497, 890, 874, 402, 864, 866, 865, 459, 293, 133, 106, 1020, 682, 375, 1151,
    1160, 1161, 1162, 1163, 1164, 1165, 1166, 1167, 1168, 1169, 436, 102, 888, 55, 49, 880, 465,
    879, 373, 678, 679, 735, 743, 744, 745, 736, 737, 738, 739, 740, 741, 742, 804, 868, 503, 158,
    160, 1093,
];

/// `ln_objs`: NIDs sorted by long name.
static LN: &[u16] = &[
    363, 405, 368, 910, 664, 177, 1220, 365, 285, 1221, 179, 785, 1219, 1131, 1132, 954, 952, 951,
    953, 1222, 1227, 1233, 1231, 1232, 1228, 1229, 1230, 131, 1024, 1023, 1159, 1158, 1152, 1154,
    1153, 1155, 1157, 1160, 1161, 1162, 1163, 1164, 1165, 1166, 1167, 1168, 1169, 783, 382, 392,
    132, 1087, 1088, 389, 384, 372, 172, 813, 849, 815, 1003, 851, 850, 811, 817, 1148, 1184, 1185,
    1186, 998, 999, 1149, 997, 979, 980, 985, 986, 812, 818, 982, 983, 809, 816, 807, 853, 808,
    852, 854, 1156, 988, 989, 810, 432, 430, 431, 433, 634, 1171, 1004, 294, 295, 296, 1140, 182,
    183, 1150, 667, 665, 647, 142, 504, 388, 383, 417, 135, 138, 171, 134, 856, 137, 648, 136, 649,
    1211, 393, 404, 72, 76, 74, 71, 58, 79, 78, 57, 59, 75, 73, 77, 139, 178, 370, 367, 369, 366,
    371, 180, 1005, 1226, 161, 69, 162, 1032, 127, 858, 164, 165, 385, 1093, 663, 1243, 1245, 1, 2,
    1116, 1117, 1118, 1119, 188, 167, 1204, 1006, 387, 1210, 1025, 1026, 512, 386, 394, 1029, 1030,
    1028, 1027, 1244, 1033, 1008, 1007, 1208, 143, 398, 1020, 130, 129, 133, 375, 1034, 1035, 12,
    402, 746, 90, 87, 103, 88, 141, 771, 89, 140, 126, 857, 748, 86, 770, 83, 666, 403, 401, 747,
    84, 85, 769, 82, 920, 184, 185, 1209, 478, 289, 287, 397, 288, 446, 364, 606, 419, 916, 948,
    896, 421, 650, 653, 904, 418, 895, 958, 420, 1198, 913, 423, 917, 949, 899, 425, 651, 654, 905,
    422, 898, 959, 424, 1199, 427, 918, 950, 902, 429, 652, 655, 906, 426, 901, 960, 428, 1200,
    914, 376, 1066, 1120, 1067, 1080, 1083, 1069, 1065, 1123, 1068, 1071, 1121, 1072, 1081, 1084,
    1074, 1070, 1124, 1073, 1076, 1122, 1077, 1082, 1085, 1079, 1075, 1125, 1078, 484, 485, 501,
    1064, 1049, 1047, 1050, 1051, 1053, 1048, 1046, 1052, 882, 91, 93, 92, 94, 1056, 1201, 1057,
    1202, 921, 922, 923, 924, 925, 926, 927, 928, 929, 930, 931, 932, 933, 934, 494, 860, 691, 692,
    697, 698, 684, 685, 686, 687, 693, 699, 700, 702, 688, 689, 690, 694, 695, 696, 701, 703, 881,
    483, 751, 962, 757, 760, 763, 964, 963, 754, 961, 766, 752, 966, 758, 761, 764, 968, 967, 755,
    965, 767, 753, 970, 759, 762, 765, 972, 971, 756, 969, 768, 443, 108, 110, 109, 111, 152, 677,
    517, 883, 1019, 1018, 54, 407, 395, 633, 894, 13, 513, 50, 53, 1090, 1091, 14, 153, 884, 806,
    805, 500, 451, 495, 434, 390, 891, 31, 643, 30, 656, 657, 29, 32, 43, 60, 62, 33, 44, 61, 658,
    659, 63, 45, 107, 871, 80, 947, 946, 28, 941, 942, 943, 944, 945, 936, 937, 938, 939, 940, 11,
    378, 887, 892, 174, 1092, 447, 471, 468, 472, 502, 449, 469, 470, 380, 391, 452, 116, 67, 66,
    113, 70, 802, 803, 1108, 1109, 1110, 1111, 1106, 1107, 297, 791, 416, 793, 794, 795, 796, 792,
    1112, 1113, 1114, 1115, 48, 632, 885, 56, 867, 462, 1126, 1127, 1128, 1129, 1130, 453, 490,
    156, 631, 509, 601, 99, 1195, 976, 1009, 814, 975, 1011, 1010, 1036, 855, 780, 781, 1102, 1103,
    1104, 1105, 797, 163, 798, 799, 800, 801, 1193, 1194, 486, 473, 466, 889, 442, 381, 824, 825,
    826, 827, 819, 829, 828, 830, 820, 823, 840, 841, 842, 843, 844, 839, 832, 833, 834, 835, 836,
    837, 838, 831, 845, 846, 847, 848, 822, 821, 266, 355, 354, 356, 399, 357, 358, 176, 788, 897,
    789, 900, 790, 903, 262, 893, 323, 326, 325, 324, 907, 908, 909, 268, 361, 362, 360, 81, 680,
    263, 334, 346, 330, 336, 335, 339, 338, 328, 329, 337, 344, 345, 343, 333, 341, 342, 340, 332,
    327, 331, 1238, 787, 1246, 1237, 1234, 1236, 1235, 1247, 1060, 408, 508, 507, 260, 1223, 302,
    298, 1225, 311, 303, 300, 310, 308, 307, 312, 301, 309, 1224, 299, 305, 306, 784, 304, 128,
    280, 274, 277, 284, 273, 283, 275, 276, 282, 278, 279, 281, 264, 347, 265, 352, 353, 348, 351,
    349, 175, 1031, 261, 258, 269, 271, 270, 272, 662, 267, 359, 259, 313, 316, 319, 318, 317, 320,
    315, 314, 322, 321, 191, 215, 218, 221, 240, 217, 222, 220, 232, 233, 238, 237, 234, 227, 231,
    236, 230, 235, 226, 229, 228, 219, 214, 216, 212, 213, 239, 223, 1086, 224, 225, 192, 243, 246,
    247, 245, 241, 242, 244, 193, 248, 190, 210, 211, 208, 207, 205, 1059, 786, 1058, 209, 206,
    204, 195, 255, 256, 253, 251, 252, 254, 189, 196, 197, 202, 203, 200, 201, 199, 198, 194, 250,
    249, 974, 991, 992, 993, 977, 990, 1001, 1176, 1173, 994, 981, 1000, 1002, 1147, 996, 987, 978,
    995, 984, 1179, 1182, 1180, 34, 35, 36, 46, 676, 1170, 461, 101, 869, 1241, 1242, 1022, 749,
    750, 181, 623, 645, 492, 646, 957, 955, 956, 150, 773, 1196, 1197, 1015, 1016, 1013, 1177,
    1178, 1012, 1183, 1017, 1014, 1063, 1039, 1041, 1038, 1040, 1045, 1218, 1043, 1037, 1042, 1044,
    477, 476, 157, 15, 480, 1190, 1191, 1188, 1174, 1175, 1187, 1181, 1192, 1189, 493, 467, 3, 7,
    257, 396, 4, 114, 104, 8, 95, 96, 875, 602, 514, 51, 911, 506, 505, 488, 1212, 1213, 1214,
    1215, 1216, 1217, 481, 173, 681, 379, 1089, 17, 491, 18, 1141, 475, 876, 935, 489, 782, 374,
    621, 9, 168, 112, 10, 169, 148, 144, 147, 146, 149, 145, 170, 68, 499, 487, 464, 863, 437, 439,
    438, 479, 456, 441, 444, 440, 455, 445, 186, 27, 187, 20, 21, 25, 26, 23, 24, 22, 151, 47,
    1061, 862, 861, 661, 683, 872, 873, 406, 409, 410, 411, 412, 413, 414, 415, 886, 510, 435, 286,
    457, 450, 98, 166, 37, 39, 38, 40, 5, 97, 915, 120, 122, 121, 123, 870, 460, 117, 119, 400,
    877, 448, 463, 19, 6, 644, 377, 919, 912, 482, 155, 291, 1240, 290, 1239, 292, 973, 159, 859,
    704, 705, 706, 707, 708, 709, 710, 711, 712, 713, 714, 715, 716, 154, 474, 717, 718, 719, 720,
    721, 722, 723, 724, 725, 726, 727, 728, 729, 730, 731, 732, 733, 734, 635, 878, 777, 779, 776,
    778, 105, 625, 515, 518, 638, 637, 636, 639, 641, 642, 640, 516, 607, 624, 620, 628, 630, 629,
    627, 626, 622, 619, 615, 616, 618, 617, 611, 609, 608, 610, 613, 614, 612, 540, 576, 570, 534,
    527, 571, 572, 535, 536, 528, 577, 541, 529, 542, 578, 579, 543, 573, 537, 600, 558, 592, 559,
    593, 599, 598, 580, 581, 544, 545, 546, 582, 583, 584, 547, 548, 549, 585, 538, 530, 574, 575,
    539, 560, 566, 563, 595, 596, 564, 565, 597, 586, 587, 550, 551, 552, 588, 589, 590, 553, 554,
    555, 591, 567, 526, 561, 522, 519, 521, 520, 556, 557, 523, 532, 524, 525, 568, 569, 531, 533,
    594, 562, 604, 603, 605, 41, 64, 115, 65, 675, 671, 672, 668, 1096, 1097, 1098, 1099, 673, 669,
    674, 1094, 1145, 1095, 1146, 670, 42, 1100, 1101, 52, 454, 496, 1062, 1142, 1172, 1143, 1144,
    1134, 1137, 1136, 1138, 1139, 1133, 1135, 1203, 1205, 16, 660, 498, 497, 890, 874, 100, 864,
    866, 865, 459, 293, 106, 1021, 682, 1151, 436, 0, 102, 888, 55, 49, 880, 465, 458, 879, 373,
    678, 679, 735, 743, 744, 745, 736, 737, 738, 739, 740, 741, 742, 804, 868, 503, 158, 160, 1207,
    1206, 125,
];

/// `obj_objs`: NIDs sorted by OID length, then contents.
static OBJ: &[u16] = &[
    0, 181, 393, 404, 645, 646, 434, 182, 379, 676, 11, 647, 380, 1170, 12, 378, 81, 512, 678, 435,
    1140, 1150, 183, 381, 1034, 1035, 1087, 1088, 677, 394, 13, 100, 105, 14, 15, 16, 660, 17, 18,
    106, 107, 859, 860, 861, 661, 862, 863, 864, 865, 866, 867, 868, 869, 870, 871, 872, 873, 874,
    875, 876, 877, 878, 879, 880, 881, 882, 883, 884, 173, 99, 101, 509, 503, 174, 885, 886, 887,
    888, 889, 890, 891, 892, 510, 400, 1089, 1090, 1091, 1092, 769, 82, 83, 84, 85, 86, 87, 88,
    141, 430, 142, 140, 770, 771, 666, 103, 89, 747, 90, 401, 126, 857, 748, 402, 403, 513, 514,
    515, 516, 517, 518, 679, 382, 383, 384, 385, 386, 387, 388, 376, 395, 19, 96, 95, 746, 910,
    519, 520, 521, 522, 523, 524, 525, 526, 527, 528, 529, 530, 531, 532, 533, 534, 535, 536, 537,
    538, 539, 540, 541, 542, 543, 544, 545, 546, 547, 548, 549, 550, 551, 552, 553, 554, 555, 556,
    557, 558, 559, 560, 561, 562, 563, 564, 565, 566, 567, 568, 569, 570, 571, 572, 573, 574, 575,
    576, 577, 578, 579, 580, 581, 582, 583, 584, 585, 586, 587, 588, 589, 590, 591, 592, 593, 594,
    595, 596, 597, 598, 599, 600, 601, 602, 603, 604, 605, 606, 620, 621, 622, 623, 607, 608, 609,
    610, 611, 612, 613, 614, 615, 616, 617, 618, 619, 636, 640, 641, 637, 638, 639, 1195, 1141,
    805, 806, 974, 1005, 1006, 1226, 1007, 1008, 1227, 184, 405, 389, 504, 104, 29, 31, 45, 30,
    377, 67, 66, 42, 32, 41, 64, 70, 115, 117, 1093, 143, 1171, 721, 722, 728, 717, 718, 704, 705,
    709, 708, 714, 723, 729, 730, 719, 720, 724, 725, 726, 727, 706, 707, 710, 711, 712, 713, 715,
    716, 731, 732, 733, 734, 624, 625, 626, 627, 628, 629, 630, 642, 735, 736, 737, 738, 739, 740,
    741, 742, 743, 744, 745, 804, 1142, 773, 807, 808, 809, 810, 811, 812, 813, 815, 816, 817, 818,
    977, 994, 1228, 1229, 1230, 1231, 1232, 1233, 1, 185, 1031, 127, 505, 506, 119, 937, 938, 939,
    940, 942, 943, 944, 945, 631, 632, 633, 634, 635, 436, 820, 819, 845, 846, 847, 848, 821, 822,
    823, 824, 825, 826, 827, 828, 829, 830, 831, 832, 833, 834, 835, 836, 837, 838, 839, 840, 841,
    842, 843, 844, 978, 981, 984, 987, 990, 991, 1179, 995, 1000, 1001, 1151, 2, 431, 432, 433,
    116, 113, 406, 407, 408, 416, 791, 792, 920, 1032, 1033, 258, 175, 259, 128, 260, 261, 262,
    263, 264, 265, 266, 267, 268, 1238, 662, 176, 507, 508, 57, 754, 766, 757, 961, 962, 963, 964,
    755, 767, 758, 965, 966, 967, 968, 756, 768, 759, 969, 970, 971, 972, 437, 1133, 1134, 1135,
    1137, 1136, 1138, 1139, 1172, 1143, 1204, 1144, 776, 777, 779, 778, 852, 853, 850, 851, 849,
    854, 1004, 979, 980, 982, 983, 985, 986, 988, 989, 1173, 1176, 992, 993, 1180, 1182, 1147, 996,
    1002, 186, 27, 187, 20, 47, 3, 257, 4, 797, 163, 798, 799, 800, 801, 1193, 1194, 37, 5, 44,
    120, 643, 680, 684, 685, 686, 687, 688, 689, 690, 691, 692, 693, 694, 695, 696, 697, 698, 699,
    700, 701, 702, 703, 409, 410, 411, 412, 413, 414, 415, 793, 794, 795, 796, 269, 270, 271, 272,
    273, 274, 275, 276, 277, 278, 279, 280, 281, 282, 283, 284, 177, 285, 286, 287, 288, 289, 290,
    291, 292, 397, 398, 663, 1020, 1239, 1240, 164, 165, 293, 129, 130, 131, 132, 294, 295, 296,
    133, 180, 297, 1022, 1023, 1024, 1025, 1026, 1027, 1028, 1029, 1030, 1131, 1132, 1219, 1220,
    1221, 1222, 298, 299, 300, 301, 302, 303, 304, 305, 306, 307, 308, 309, 310, 311, 312, 784,
    1223, 1224, 1225, 313, 314, 323, 324, 325, 326, 327, 328, 329, 330, 331, 332, 333, 334, 335,
    336, 337, 338, 339, 340, 341, 342, 343, 344, 345, 346, 347, 858, 1209, 1210, 1211, 1208, 348,
    349, 351, 352, 353, 354, 355, 356, 357, 358, 399, 359, 360, 361, 362, 1241, 1242, 664, 665,
    667, 178, 179, 363, 364, 785, 1243, 1244, 1245, 780, 781, 913, 914, 58, 59, 438, 439, 440, 441,
    1065, 1066, 1067, 1068, 1069, 1070, 1071, 1072, 1073, 1074, 1075, 1076, 1077, 1078, 1079, 1123,
    1124, 1125, 1120, 1121, 1122, 1174, 1175, 1177, 1178, 1181, 1183, 1148, 1184, 1185, 1186, 997,
    998, 999, 1149, 1003, 108, 112, 782, 783, 6, 7, 396, 8, 65, 644, 919, 911, 935, 912, 668, 669,
    670, 671, 1145, 1146, 28, 9, 10, 168, 169, 170, 68, 69, 161, 162, 21, 22, 23, 24, 25, 26, 48,
    49, 50, 51, 52, 53, 54, 55, 56, 172, 167, 188, 156, 157, 681, 682, 683, 417, 856, 390, 91, 973,
    315, 316, 317, 318, 319, 320, 321, 322, 365, 366, 367, 368, 369, 370, 371, 372, 373, 374, 375,
    921, 922, 923, 924, 925, 926, 927, 928, 929, 930, 931, 932, 933, 934, 936, 941, 418, 419, 420,
    421, 788, 895, 896, 897, 422, 423, 424, 425, 789, 898, 899, 900, 426, 427, 428, 429, 790, 901,
    902, 903, 672, 673, 674, 675, 1094, 1095, 1096, 1097, 1098, 1099, 1100, 1101, 1102, 1103, 1104,
    1105, 1196, 1197, 802, 803, 1106, 1107, 1108, 1109, 1110, 1111, 1112, 1113, 1114, 1115, 1116,
    1117, 1118, 1119, 71, 72, 73, 74, 75, 76, 77, 78, 79, 139, 458, 459, 460, 461, 462, 463, 464,
    465, 466, 467, 468, 469, 470, 471, 472, 473, 474, 475, 476, 477, 391, 478, 479, 480, 481, 482,
    483, 484, 485, 486, 487, 488, 489, 490, 102, 491, 492, 493, 494, 495, 496, 497, 498, 499, 500,
    501, 502, 442, 443, 444, 445, 446, 447, 448, 449, 392, 450, 451, 452, 453, 454, 455, 456, 457,
    1152, 1156, 1157, 189, 190, 191, 192, 193, 194, 195, 158, 159, 160, 144, 145, 146, 147, 148,
    149, 171, 134, 135, 136, 137, 138, 648, 649, 1201, 1202, 951, 952, 953, 954, 751, 752, 753,
    907, 908, 909, 1153, 1154, 1155, 1158, 196, 197, 198, 199, 200, 201, 202, 203, 204, 205, 206,
    207, 208, 209, 210, 211, 786, 1058, 1059, 1234, 1235, 787, 1060, 1236, 1237, 1246, 1247, 212,
    213, 214, 215, 216, 217, 218, 219, 220, 221, 222, 223, 224, 225, 226, 227, 228, 229, 230, 231,
    232, 233, 234, 235, 236, 237, 238, 239, 240, 1086, 241, 242, 243, 244, 245, 246, 247, 125, 893,
    248, 249, 250, 251, 252, 253, 254, 255, 256, 150, 151, 152, 153, 154, 155, 34, 955, 956, 957,
    1056, 1057, 1159, 1160, 1161, 1162, 1163, 1164, 1165, 1166, 1167, 1168, 1169,
];

type Obj = (Option<&'static str>, Option<&'static str>, &'static [u8]);

/// The objects `OBJ_create` added, by NID (`obj_dat.c`'s `added` table),
/// the first libcrypto NID not copied in yet, the next NID for pure-Rust
/// `OBJ_create`, and any pure-Rust objects waiting to be mirrored if
/// libcrypto is loaded later. They live as long as the process, as
/// libcrypto's do.
struct AddedTable {
    libcrypto_next: i32,
    rust_next: i32,
    entries: Vec<(i32, Obj)>,
    pending_for_libcrypto: Vec<(Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>)>,
}

static ADDED: std::sync::RwLock<AddedTable> = std::sync::RwLock::new(AddedTable {
    libcrypto_next: 0,
    rust_next: 0,
    entries: Vec::new(),
    pending_for_libcrypto: Vec::new(),
});

/// The added object `f` picks. libcrypto's start-up configuration may add
/// objects: they are copied in first ([`crate::ffi::settle_objects`]).
fn added_find(f: impl Fn(&(i32, Obj)) -> bool) -> Option<(i32, Obj)> {
    crate::ffi::settle_objects();
    let t = ADDED
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    t.entries.iter().find(|o| f(o)).copied()
}

/// `NUM_NID`: the NID `OBJ_new_nid` gives the first added object.
pub fn num_nid() -> i32 {
    i32::try_from(OBJS.len()).unwrap_or(i32::MAX)
}

/// The NIDs of `[from, to)` not taken yet, for [`add_object`]: the range
/// still to be looked at after the last call.
pub fn added_range(to: i32) -> std::ops::Range<i32> {
    let mut t = ADDED
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let from = t.libcrypto_next.max(num_nid());
    t.libcrypto_next = to.max(from);
    from..to
}

/// `OBJ_add_object` of an object libcrypto added as `nid`.
pub fn add_object(nid: i32, sn: Option<String>, ln: Option<String>, der: Vec<u8>) {
    let mut t = ADDED
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if t.entries.iter().any(|&(n, o)| {
        n == nid
            || (!der.is_empty() && o.2 == der.as_slice())
            || sn.as_deref().is_some_and(|s| o.0 == Some(s))
            || ln.as_deref().is_some_and(|l| o.1 == Some(l))
    }) {
        return;
    }
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let obj = (
        sn.map(leak),
        ln.map(leak),
        &*Box::leak(der.into_boxed_slice()),
    );
    t.rust_next = t.rust_next.max(nid + 1);
    t.entries.push((nid, obj));
}

/// Objects created in pure Rust before libcrypto was loaded; `ffi::init`
/// drains and replays them into libcrypto so both tables agree.
pub(crate) fn drain_pending_for_libcrypto() -> Vec<(Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>)> {
    let mut t = ADDED
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::take(&mut t.pending_for_libcrypto)
}

/// `OBJ_R_OID_EXISTS`.
const OBJ_R_OID_EXISTS: u32 = 102;

/// `OBJ_create(oid, sn, ln)` in pure Rust (mirroring `crypto/objects/obj_dat.c`)
/// so standard `openssl.cnf` `[new_oids]` sections do not force `dlopen("libcrypto")`.
/// When libcrypto is already loaded in the process, delegates through `ffi` so both
/// tables stay in lockstep.
pub fn create(oid: &[u8], sn: Option<&[u8]>, ln: Option<&[u8]>) -> i32 {
    if crate::ffi::libcrypto_present() {
        return crate::ffi::obj_create_ex(oid, sn, ln);
    }
    let sn = sn.map(until_nul);
    let ln = ln.map(until_nul);
    if sn.is_some_and(|s| sn2nid_bytes(s) != 0) || ln.is_some_and(|l| ln2nid_bytes(l) != 0) {
        crate::pk::err::raise(crate::pk::err::lib::OBJ, OBJ_R_OID_EXISTS);
        return 0;
    }
    let oid = until_nul(oid);
    let Some(der) = a2d_object(oid) else {
        return 0;
    };
    if obj2nid(&der) != 0 {
        crate::pk::err::raise(crate::pk::err::lib::OBJ, OBJ_R_OID_EXISTS);
        return 0;
    }
    let mut t = ADDED
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Re-check under the write lock against concurrent creators.
    if sn.is_some_and(|s| {
        t.entries
            .iter()
            .any(|o| o.1 .0.is_some_and(|x| x.as_bytes() == s))
    }) || ln.is_some_and(|l| {
        t.entries
            .iter()
            .any(|o| o.1 .1.is_some_and(|x| x.as_bytes() == l))
    }) || t.entries.iter().any(|o| o.1 .2 == der.as_slice())
    {
        crate::pk::err::raise(crate::pk::err::lib::OBJ, OBJ_R_OID_EXISTS);
        return 0;
    }
    let nid = t.rust_next.max(num_nid());
    t.rust_next = nid + 1;
    let leak_bytes = |b: &[u8]| -> &'static str {
        Box::leak(String::from_utf8_lossy(b).into_owned().into_boxed_str())
    };
    let obj = (
        sn.map(leak_bytes),
        ln.map(leak_bytes),
        &*Box::leak(der.into_boxed_slice()),
    );
    t.entries.push((nid, obj));
    t.pending_for_libcrypto.push((
        oid.to_vec(),
        sn.map(<[u8]>::to_vec),
        ln.map(<[u8]>::to_vec),
    ));
    nid
}

/// `OBJ_create_objects(BIO *)` over raw file bytes (`crypto/objects/obj_dat.c`).
pub fn create_objects(data: &[u8]) -> i32 {
    let mut num = 0i32;
    for raw_line in data.split(|&b| b == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let line = until_nul(line);
        let Some(&first) = line.first() else {
            return num;
        };
        if !first.is_ascii_alphanumeric() {
            return num;
        }
        let oid_end = line
            .iter()
            .position(|&b| !(b.is_ascii_digit() || b == b'.'))
            .unwrap_or(line.len());
        let oid = &line[..oid_end];
        if oid.is_empty() {
            return num;
        }
        let rest = &line[oid_end..];
        let rest = rest
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .map_or(&[][..], |i| &rest[i..]);
        let (sn, ln) = if rest.is_empty() {
            (None, None)
        } else {
            let sn_end = rest
                .iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(rest.len());
            let sn = &rest[..sn_end];
            let after_sn = &rest[sn_end..];
            let ln = after_sn
                .iter()
                .position(|b| !b.is_ascii_whitespace())
                .map(|i| &after_sn[i..])
                .filter(|s| !s.is_empty());
            (Some(sn), ln)
        };
        if create(oid, sn, ln) == 0 {
            return num;
        }
        num += 1;
    }
    num
}

/// `OBJ_nid2obj`: the OID contents (empty for `NID_undef`), or `None`
/// with `OBJ_R_UNKNOWN_NID`, which libcrypto leaves out for a NID past its
/// table while no object has been added.
pub fn nid2obj(nid: i32) -> Option<Vec<u8>> {
    if let Some(d) = nid2der(nid) {
        return Some(d.to_vec());
    }
    let in_table = usize::try_from(nid).is_ok_and(|n| n < OBJS.len());
    crate::ffi::settle_objects();
    let added = !ADDED
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entries
        .is_empty();
    if in_table || added {
        crate::pk::err::raise(crate::pk::err::lib::OBJ, 101);
    }
    None
}

fn entry(nid: i32) -> Option<Obj> {
    match OBJS.get(usize::try_from(nid).ok()?) {
        Some(e) => Some(*e),
        None => added_find(|o| o.0 == nid).map(|o| o.1),
    }
}

/// `OBJ_nid2sn`.
pub fn nid2sn(nid: i32) -> Option<&'static str> {
    entry(nid)?.0
}

/// `OBJ_nid2ln`.
pub fn nid2ln(nid: i32) -> Option<&'static str> {
    entry(nid)?.1
}

/// The OID contents of `nid` (`OBJ_nid2obj`), empty for `NID_undef`.
pub fn nid2der(nid: i32) -> Option<&'static [u8]> {
    let e = entry(nid)?;
    if usize::try_from(nid).is_ok_and(|n| n < OBJS.len()) {
        e.0.map(|_| e.2)
    } else {
        Some(e.2)
    }
}

/// `OBJ_bsearch_ex_` with no flags: the probe order decides which of two
/// equal names (`NULL` is both nid 393 and 404) is found, so it is kept.
fn search(index: &[u16], cmp: impl Fn(&(Option<&str>, Option<&str>, &[u8])) -> Ordering) -> i32 {
    let (mut l, mut h) = (0, index.len());
    while l < h {
        let i = usize::midpoint(l, h);
        // The comparison is key against entry: reverse the entry-key order.
        match OBJS.get(usize::from(index[i])).map_or(Ordering::Less, &cmp) {
            Ordering::Greater => h = i,
            Ordering::Less => l = i + 1,
            Ordering::Equal => return i32::from(index[i]),
        }
    }
    0
}

/// `OBJ_sn2nid`: 0 (`NID_undef`) when unknown. C reads the name up to
/// its first NUL. An added object never shares a built-in one's name or
/// OID (`OBJ_create` refuses it), so which table is searched first makes
/// no difference.
pub fn sn2nid(sn: &str) -> i32 {
    sn2nid_bytes(sn.as_bytes())
}

/// [`sn2nid`] of a name that may not be UTF-8.
pub fn sn2nid_bytes(sn: &[u8]) -> i32 {
    let sn = until_nul(sn);
    match search(SN, |e| e.0.unwrap_or("").as_bytes().cmp(sn)) {
        0 => added_find(|o| o.1 .0.is_some_and(|s| s.as_bytes() == sn)).map_or(0, |o| o.0),
        n => n,
    }
}

/// `OBJ_ln2nid`.
pub fn ln2nid(ln: &str) -> i32 {
    ln2nid_bytes(ln.as_bytes())
}

/// [`ln2nid`] of a name that may not be UTF-8.
pub fn ln2nid_bytes(ln: &[u8]) -> i32 {
    let ln = until_nul(ln);
    match search(LN, |e| e.1.unwrap_or("").as_bytes().cmp(ln)) {
        0 => added_find(|o| o.1 .1.is_some_and(|s| s.as_bytes() == ln)).map_or(0, |o| o.0),
        n => n,
    }
}

fn until_nul(s: &[u8]) -> &[u8] {
    s.iter().position(|&b| b == 0).map_or(s, |i| &s[..i])
}

/// `OBJ_obj2nid` over OID contents.
pub fn obj2nid(der: &[u8]) -> i32 {
    if der.is_empty() {
        return 0;
    }
    match search(OBJ, |e| {
        e.2.len().cmp(&der.len()).then_with(|| e.2.cmp(der))
    }) {
        0 => added_find(|o| !o.1 .2.is_empty() && o.1 .2 == der).map_or(0, |o| o.0),
        n => n,
    }
}

/// The dotted-decimal form of OID contents (`OBJ_obj2txt` with
/// `no_name`), or `None` when the encoding is malformed.
pub fn dotted(der: &[u8]) -> Option<String> {
    let mut out = String::new();
    let mut v: u128 = 0;
    let mut first = true;
    let mut pending = false;
    for &b in der {
        if !pending && b == 0x80 {
            return None;
        }
        v = v.checked_mul(128)? | u128::from(b & 0x7F);
        pending = b & 0x80 != 0;
        if pending {
            continue;
        }
        if first {
            let (a, rest) = match v {
                0..=39 => (0, v),
                40..=79 => (1, v - 40),
                _ => (2, v - 80),
            };
            let _ = write!(out, "{a}.{rest}");
            first = false;
        } else {
            let _ = write!(out, ".{v}");
        }
        v = 0;
    }
    if pending || first {
        return None;
    }
    Some(out)
}

/// `OBJ_obj2txt(buf, len, obj, 0)`: the long name when the object is
/// known, else the dotted form.
pub fn obj2txt(der: &[u8]) -> Option<String> {
    match obj2nid(der) {
        0 => dotted(der),
        nid => nid2ln(nid).map(str::to_owned),
    }
}

/// Dotted text to OID contents (`a2d_ASN1_OBJECT`), `None` when the text
/// is not a valid dotted OID.
pub fn dotted_to_der(text: &str) -> Option<Vec<u8>> {
    let parts: Vec<u128> = text
        .split('.')
        .map(|p| {
            if p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()) {
                None
            } else {
                p.parse().ok()
            }
        })
        .collect::<Option<_>>()?;
    if parts.len() < 2 || parts[0] > 2 || (parts[0] < 2 && parts[1] >= 40) {
        return None;
    }
    let mut out = Vec::new();
    let mut put = |mut v: u128| {
        let mut tmp = vec![u8::try_from(v & 0x7F).unwrap_or(0)];
        v >>= 7;
        while v > 0 {
            tmp.push(u8::try_from(v & 0x7F).unwrap_or(0) | 0x80);
            v >>= 7;
        }
        tmp.reverse();
        out.extend_from_slice(&tmp);
    };
    put(parts[0].checked_mul(40)?.checked_add(parts[1])?);
    for &p in &parts[2..] {
        put(p);
    }
    Some(out)
}

/// `OBJ_txt2nid`: a short name, a long name or a dotted OID.
pub fn txt2nid(text: &str) -> i32 {
    match sn2nid(text) {
        0 => match ln2nid(text) {
            0 => dotted_to_der(text).map_or(0, |d| obj2nid(&d)),
            n => n,
        },
        n => n,
    }
}

/// `OBJ_R_UNKNOWN_OBJECT_NAME`.
const OBJ_R_UNKNOWN_OBJECT_NAME: u32 = 103;

/// `a2d_ASN1_OBJECT(NULL, 0, buf, -1)` and the contents it writes: the
/// arcs of `text` (separated by `.` or a space) in base 128, or `None`,
/// with the error libcrypto raises if it raises one ("1." and "12" fail
/// without one).
fn a2d_object(text: &[u8]) -> Option<Vec<u8>> {
    use crate::pk::err::{lib, raise};
    let mut p = text.iter().copied();
    let mut num = text.len();
    let Some(c @ b'0'..=b'2') = p.next() else {
        raise(lib::ASN1, 122);
        return None;
    };
    let first = u32::from(c - b'0');
    num = num.saturating_sub(1);
    if num == 0 {
        raise(lib::ASN1, 138);
        return None;
    }
    let mut c = p.next().unwrap_or(0);
    num -= 1;
    let mut out = Vec::new();
    while num > 0 {
        if c != b'.' && c != b' ' {
            raise(lib::ASN1, 131);
            return None;
        }
        // The arc, as big-endian base-256 digits (C switches to a BIGNUM
        // when it outgrows an unsigned long: the value is the same).
        let mut arc: Vec<u8> = Vec::new();
        while num > 0 {
            num -= 1;
            c = p.next().unwrap_or(0);
            if c == b' ' || c == b'.' {
                break;
            }
            if !c.is_ascii_digit() {
                raise(lib::ASN1, 130);
                return None;
            }
            mul_add(&mut arc, 10, u32::from(c - b'0'));
        }
        if out.is_empty() {
            if first < 2 && !arc_below(&arc, 40) {
                raise(lib::ASN1, 147);
                return None;
            }
            mul_add(&mut arc, 1, first * 40);
        }
        // Base 128, most significant group first.
        let mut groups = Vec::new();
        loop {
            groups.push(div_rem(&mut arc, 128));
            if arc.iter().all(|&b| b == 0) {
                break;
            }
        }
        let last = groups.len() - 1;
        for (i, g) in groups.iter().rev().enumerate() {
            out.push(if i == last { *g } else { *g | 0x80 });
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// `n = n * m + a` over big-endian bytes.
fn mul_add(n: &mut Vec<u8>, m: u32, a: u32) {
    let mut carry = a;
    for b in n.iter_mut().rev() {
        let v = u32::from(*b) * m + carry;
        *b = v.to_le_bytes()[0];
        carry = v >> 8;
    }
    while carry > 0 {
        n.insert(0, carry.to_le_bytes()[0]);
        carry >>= 8;
    }
}

/// `n /= d`, returning the remainder, over big-endian bytes.
fn div_rem(n: &mut [u8], d: u32) -> u8 {
    let mut rem = 0u32;
    for b in n.iter_mut() {
        let v = (rem << 8) | u32::from(*b);
        *b = u8::try_from(v / d).unwrap_or(0);
        rem = v % d;
    }
    u8::try_from(rem).unwrap_or(0)
}

/// Whether the big-endian `n` is below `v`.
fn arc_below(n: &[u8], v: u8) -> bool {
    let n = &n[n.iter().position(|&b| b != 0).unwrap_or(n.len())..];
    n.len() <= 1 && n.first().copied().unwrap_or(0) < v
}

/// `OBJ_txt2obj(text, no_name)`: the OID contents of a short name, a long
/// name or (always, with `no_name`) a dotted OID, raising libcrypto's
/// errors when there is none. C reads the text up to its first NUL.
pub fn txt2obj(text: &[u8], no_name: bool) -> Option<Vec<u8>> {
    let text = until_nul(text);
    if !no_name {
        let nid = match sn2nid_bytes(text) {
            0 => ln2nid_bytes(text),
            n => n,
        };
        if nid != 0 {
            return nid2der(nid).map(<[u8]>::to_vec);
        }
        if !text.first().is_some_and(u8::is_ascii_digit) {
            crate::pk::err::raise(crate::pk::err::lib::OBJ, OBJ_R_UNKNOWN_OBJECT_NAME);
            return None;
        }
    }
    a2d_object(text)
}

/// `OBJ_txt2nid`, raising the errors [`txt2obj`] raises.
pub fn txt2nid_raising(text: &[u8]) -> i32 {
    // A name gives its NID, also one with no OID, which `OBJ_nid2obj`
    // keeps in the object it makes.
    let t = until_nul(text);
    match sn2nid_bytes(t) {
        0 => match ln2nid_bytes(t) {
            0 => txt2obj(t, false).map_or(0, |der| obj2nid(&der)),
            n => n,
        },
        n => n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn created_objects_are_found_as_libcrypto_finds_them() {
        crate::ffi::init();
        let nid = crate::ffi::obj_create(b"1.3.6.1.4.1.99999.78", b"rustObjCreateTest");
        assert!(nid >= num_nid(), "{nid}");
        let der = dotted_to_der("1.3.6.1.4.1.99999.78").unwrap();
        assert_eq!(obj2nid(&der), nid);
        assert_eq!(sn2nid("rustObjCreateTest"), nid);
        assert_eq!(ln2nid("rustObjCreateTest"), nid);
        assert_eq!(sn2nid_bytes(b"rustObjCreateTest\0x"), nid);
        assert_eq!(txt2nid("rustObjCreateTest"), nid);
        assert_eq!(txt2nid("1.3.6.1.4.1.99999.78"), nid);
        assert_eq!(nid2sn(nid), Some("rustObjCreateTest"));
        assert_eq!(nid2ln(nid), Some("rustObjCreateTest"));
        assert_eq!(nid2der(nid), Some(&der[..]));
        assert_eq!(crate::ffi::sn2nid(b"rustObjCreateTest"), nid);
        // A second create of the name fails in libcrypto and adds nothing.
        assert_eq!(
            crate::ffi::obj_create(b"1.3.6.1.4.1.99999.79", b"rustObjCreateTest"),
            0
        );
        crate::ffi::err_clear();
        assert_eq!(obj2nid(&dotted_to_der("1.3.6.1.4.1.99999.79").unwrap()), 0);
        assert_eq!(nid2sn(nid + 1000), None);
    }

    /// Every built-in object resolves both ways as libcrypto's table does.
    #[test]
    fn matches_libcrypto() {
        for nid in 0..i32::try_from(OBJS.len()).unwrap_or(0) {
            assert_eq!(nid2sn(nid), crate::ffi::nid2sn(nid).as_deref(), "{nid}");
            assert_eq!(nid2ln(nid), crate::ffi::nid2ln(nid).as_deref(), "{nid}");
            if let Some(sn) = nid2sn(nid) {
                assert_eq!(sn2nid(sn), crate::ffi::sn2nid(sn.as_bytes()), "{sn}");
            }
            if let Some(der) = nid2der(nid).filter(|d| !d.is_empty()) {
                let d = dotted(der).unwrap_or_default();
                assert_eq!(dotted_to_der(&d).as_deref(), Some(der), "{d}");
            }
        }
        assert_eq!(sn2nid("prime256v1"), 415);
        assert_eq!(sn2nid("sha256"), 0);
        assert_eq!(ln2nid("sha256"), 672);
        assert_eq!(txt2nid("1.2.840.10045.3.1.7"), 415);
        assert_eq!(obj2txt(&[0x2A, 0x03]).as_deref(), Some("1.2.3"));
    }

    /// `OBJ_txt2nid` of every name and of numeric forms, good and bad,
    /// gives libcrypto's NID and errors.
    #[test]
    fn txt2nid_raising_as_libcrypto() {
        crate::ffi::init();
        let drain = || {
            std::iter::from_fn(|| Some(crate::pk::err::get_error()).filter(|&e| e != 0))
                .collect::<Vec<_>>()
        };
        let mut texts: Vec<Vec<u8>> = [
            "1.2.3",
            "1.",
            "12",
            "3.1",
            "1.40",
            "1.39",
            "2.999",
            "0.39",
            "0.40",
            "1.2.3.",
            "1..2",
            " 1.2",
            "1 2 3",
            "1.2 3",
            "foo",
            "",
            "1.2.840.113549.1.1.11",
            "2.5.4.3",
            "2.99999999999999999999999",
            "1.99999999999999999999",
            "1.2.3a",
            "1.-2",
            "1.+2",
            "1.2\x003",
            "9",
            "0",
            "2",
            "2.",
            "UNDEF",
            "undefined",
            "CN",
            "commonName",
        ]
        .iter()
        .map(|t| t.as_bytes().to_vec())
        .collect();
        for nid in 0..i32::try_from(OBJS.len()).unwrap_or(0) {
            texts.extend(nid2sn(nid).map(|s| s.as_bytes().to_vec()));
            texts.extend(nid2ln(nid).map(|s| s.as_bytes().to_vec()));
        }
        for t in &texts {
            crate::evp::err_clear();
            let ours = (txt2nid_raising(t), drain());
            let theirs = (crate::ffi::txt2nid(t), drain());
            assert_eq!(ours, theirs, "{}", String::from_utf8_lossy(t));
        }
    }
}
