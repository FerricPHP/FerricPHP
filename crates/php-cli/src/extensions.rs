// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The native extensions linked into the `php` binary.
//!
//! Binding crates (`crates/php-ext-*`) add one line here (and a dependency
//! in `crates/php-cli/Cargo.toml`); see `crates/php-vm/EXTENSIONS.md`.
//! An extension behind a Cargo feature (`ext-*`) carries the feature's
//! `cfg` here.

use php_vm::ext::Extension;

/// Hands every linked extension, in registration order, to the macro
/// `$each`.
macro_rules! each_extension {
    ($each:ident) => {
        $each!(php_ext_stdstr::StdStr);
        $each!(php_ext_streams::Streams);
        $each!(php_ext_date::Date);
        $each!(php_ext_ctype::Ctype);
        $each!(php_ext_json::Json);
        $each!(php_ext_hash::Hash);
        $each!(php_ext_random::Random);
        $each!(php_ext_filter::Filter);
        $each!(php_ext_pcre::Pcre);
        $each!(php_ext_stdarr::StdArray);
        $each!(php_ext_stdmisc::StdMisc);
        $each!(php_ext_spl::Spl);
        $each!(php_ext_mbstring::Mbstring);
        $each!(php_ext_pdo::Pdo);
        $each!(php_ext_session::Session);
        $each!(php_ext_openssl::OpenSsl);
        #[cfg(feature = "ext-sodium")]
        $each!(php_ext_sodium::Sodium);
        #[cfg(feature = "ext-fileinfo")]
        $each!(php_ext_fileinfo::Fileinfo);
        $each!(php_ext_posix::PosixExt);
        #[cfg(feature = "ext-iconv")]
        $each!(php_ext_iconv::IconvExt);
        #[cfg(feature = "ext-intl")]
        $each!(php_ext_intl::Intl);
        $each!(php_ext_exif::Exif);
        $each!(php_ext_uri::Uri);
        $each!(php_ext_zlib::Zlib);
        $each!(php_ext_zlib::Bz2);
        #[cfg(feature = "ext-zip")]
        $each!(php_ext_zip::Zip);
        $each!(php_ext_phar::Phar);
        #[cfg(feature = "ext-gettext")]
        $each!(php_ext_gettext::Gettext);
        $each!(php_ext_sysv::Sysvmsg);
        $each!(php_ext_sysv::Sysvsem);
        $each!(php_ext_sysv::Sysvshm);
        $each!(php_ext_sysv::Shmop);
        $each!(php_ext_pcntl::PcntlExt);
        $each!(php_ext_sockets::SocketsExt);
        $each!(php_ext_calendar::Calendar);
        $each!(php_ext_bcmath::Bcmath);
        $each!(php_ext_mysqli::Mysqli);
        #[cfg(feature = "ext-gmp")]
        $each!(php_ext_gmp::Gmp);
        #[cfg(feature = "ext-xml")]
        $each!(php_ext_xml::Libxml);
        #[cfg(feature = "ext-xml")]
        $each!(php_ext_xml::Xml);
        #[cfg(feature = "ext-xml")]
        $each!(php_ext_xml::XmlWriter);
        #[cfg(feature = "ext-xml")]
        $each!(php_ext_soap::Soap);
        #[cfg(feature = "ext-xml")]
        $each!(php_ext_xmlreader::XmlReaderExt);
        #[cfg(feature = "ext-xml")]
        $each!(php_ext_simplexml::SimpleXml);
        #[cfg(feature = "ext-xml")]
        $each!(php_ext_dom::Dom);
        #[cfg(feature = "ext-xsl")]
        $each!(php_ext_xsl::Xsl);
        $each!(php_ext_tokenizer::Tokenizer);
        $each!(php_ext_ftp::Ftp);
        #[cfg(feature = "ext-curl")]
        $each!(php_ext_curl::Curl);
        $each!(php_cli_server::sapi::Rfc1867Constants);
        #[cfg(feature = "ext-gd")]
        $each!(php_ext_gd::Gd);
        #[cfg(feature = "ext-zendtest")]
        $each!(php_ext_zendtest::ZendTest);
        $each!(php_ext_opcache::Opcache);
    };
}

/// The number of extensions with every feature on.
const MAX: usize = 53;

/// Runs a closure with borrowed references to all linked extensions, avoiding heap allocations.
pub fn with_all_extensions<R>(f: impl FnOnce(&[&dyn Extension]) -> R) -> R {
    let mut refs: [&dyn Extension; MAX] = [&php_ext_stdstr::StdStr; MAX];
    let mut n = 0;
    macro_rules! put {
        ($e:path) => {
            refs[n] = &$e;
            n += 1;
        };
    }
    each_extension!(put);
    f(&refs[..n])
}

/// All linked extensions, in registration order.
pub fn all() -> Vec<Box<dyn Extension>> {
    let mut all: Vec<Box<dyn Extension>> = Vec::with_capacity(MAX);
    macro_rules! put {
        ($e:path) => {
            all.push(Box::new($e));
        };
    }
    each_extension!(put);
    all
}
