// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Startup configuration returned by `get_cfg_var()`, distinct from INI values.
//! References: `main/php_ini.c`, `ext/standard/basic_functions.c`.

use php_runtime::{ArrayKey, HashTable, Value, ZArray, ZStr};
use php_support::ini::{IniKey, IniMap, IniScalar, IniValue};

use crate::Vm;

impl Vm {
    /// Installs the complete SAPI configuration hash without altering directives.
    /// Runtime `ini_set()` changes do not change this startup snapshot.
    pub fn set_configuration(&mut self, configuration: IniMap) {
        self.configuration = Some(configuration);
        self.configuration_names.take();
    }

    /// Looks up an exact configuration key, returning a fresh array when needed.
    /// Embedders without a complete hash retain the scalar registry lookup.
    pub fn configuration_value(&self, name: &[u8]) -> Option<Value> {
        if let Some(configuration) = &self.configuration {
            return configuration.get_bytes(name).map(configuration_value);
        }
        if let Ok(s) = std::str::from_utf8(name) {
            return self.ini.config_value(s).map(|v| Value::Str(ZStr::from(v)));
        }
        let name = php_runtime::message::text(name);
        self.ini
            .config_value(&name)
            .map(|v| Value::Str(ZStr::from(v)))
    }
}

impl Vm {
    /// [`Vm::configuration_value`] of a PHP string, which has its hash.
    pub(crate) fn configuration_value_of(&self, name: &ZStr) -> Option<Value> {
        let Some(configuration) = &self.configuration else {
            return self.configuration_value(name.as_bytes());
        };
        let names = self.configuration_names.get_or_init(|| {
            php_memlimit::cached(|| {
                let mut names = HashTable::new();
                for (at, (key, _)) in (0..).zip(configuration.iter()) {
                    // (An integer key is no name.)
                    if let IniKey::Str(key) = key {
                        names.insert_str_raw(ZStr::from(key.as_slice()), Value::Int(at));
                    }
                }
                names
            })
        });
        let at = names.get_str(name)?.as_int()?;
        configuration
            .value_at(usize::try_from(at).ok()?)
            .map(configuration_value)
    }
}

fn configuration_value(value: &IniValue) -> Value {
    match value {
        IniValue::Scalar(IniScalar::Str(s)) => Value::Str(ZStr::from(s.as_slice())),
        IniValue::Scalar(IniScalar::Bool(true)) => Value::Str(ZStr::from("1")),
        IniValue::Scalar(IniScalar::Bool(false) | IniScalar::Null) => Value::Str(ZStr::empty()),
        IniValue::Scalar(other) => Value::Str(ZStr::from(other.to_bytes())),
        IniValue::Array(map) => {
            let mut table = HashTable::new();
            for (key, value) in map.iter() {
                let converted = configuration_value(value);
                match key {
                    IniKey::Int(key) => {
                        table.insert(ArrayKey::Int(*key), converted);
                    }
                    IniKey::Str(key) if matches!(value, IniValue::Scalar(_)) => {
                        // add_config_entry() uses symtable semantics only for scalars.
                        table.insert(ArrayKey::from_bytes(key), converted);
                    }
                    IniKey::Str(key) => {
                        table.insert_str_raw(ZStr::from(key.as_slice()), converted);
                    }
                }
            }
            Value::Array(ZArray::from_table(table))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VmOptions;
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};
    use php_support::ini::IniScalar;

    #[test]
    fn configuration_snapshot_uses_exact_bytes_and_replaces_previous_hash() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let mut config = IniMap::new();
        config.insert(
            IniKey::Str(vec![0xff]),
            IniValue::Scalar(IniScalar::Str(b"value".to_vec())),
        );
        vm.set_configuration(config);
        assert!(matches!(
            vm.configuration_value(&[0xff]).map(Value::into_owned),
            Some(Owned::Str(value)) if value.as_bytes() == b"value"
        ));
        assert!(vm.configuration_value("\u{fffd}".as_bytes()).is_none());
        assert!(vm.configuration_value(&[0xff, 0]).is_none());
        vm.set_configuration(IniMap::new());
        assert!(vm.configuration_value(&[0xff]).is_none());
        assert!(vm.configuration_value(b"precision").is_none());
    }
}
