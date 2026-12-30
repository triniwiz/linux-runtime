//! Runs against metadata produced by `metadata-generator/tests/test-mdg-executable.sh` or
//! `harmonyos/scripts/generate-metadata.sh`.
//! Set `NS_TEST_METADATA` to point at a different file. Skipped when missing.

use nativescript_metadata::{MetaFile, MetaKind, Type};
use std::path::PathBuf;

#[cfg(not(target_env = "ohos"))]
#[path = "platform/linux.rs"]
mod platform;
#[cfg(target_env = "ohos")]
#[path = "platform/ohos.rs"]
mod platform;

fn metadata() -> Option<MetaFile> {
    let path = std::env::var_os("NS_TEST_METADATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(platform::METADATA.replace("{arch}", std::env::consts::ARCH))
        });
    if !path.exists() {
        eprintln!(
            "skipping: {} not found, run {}",
            path.display(),
            platform::GENERATOR
        );
        return None;
    }
    Some(MetaFile::open(&path).expect("open metadata"))
}

#[test]
fn every_declaration_is_reachable_by_name() {
    let Some(file) = metadata() else { return };
    let mut count = 0;
    for meta in file.iter() {
        count += 1;
        let found = file
            .find(meta.js_name())
            .unwrap_or_else(|| panic!("{} not found by js name, hash mismatch?", meta.js_name()));
        assert_eq!(found.js_name(), meta.js_name());
    }
    assert!(count > 5000, "only {count} declarations");
}

#[test]
fn modules_and_libraries() {
    let Some(file) = metadata() else { return };
    let libc = file
        .modules()
        .find(|m| m.name() == "libc")
        .expect("libc module");
    assert!(libc.is_system());
    let libs: Vec<_> = libc.libraries().map(|l| l.name()).collect();
    assert_eq!(libs, platform::LIBC);

    let puts = file.find("puts").unwrap();
    assert_eq!(puts.module().name(), "libc");
}

#[test]
fn functions() {
    let Some(file) = metadata() else { return };
    let strlen = file.find("strlen").unwrap();
    assert_eq!(strlen.kind(), MetaKind::Function);
    assert_eq!(
        strlen.signature().unwrap(),
        vec![Type::ULong, Type::ConstCString]
    );
    assert!(!strlen.is_variadic());

    let printf = file.find("printf").unwrap();
    assert!(printf.is_variadic());
    assert_eq!(
        printf.signature().unwrap(),
        vec![Type::Int, Type::ConstCString]
    );

    let qsort = file.find("qsort").unwrap();
    let sig = qsort.signature().unwrap();
    assert_eq!(sig.len(), 5);
    assert!(matches!(&sig[4], Type::FunctionPointer(cmp) if cmp.len() == 3 && cmp[0] == Type::Int));

    let strtold = file.find("strtold").unwrap();
    assert_eq!(strtold.signature().unwrap()[0], Type::LongDouble);
}

#[test]
fn records() {
    let Some(file) = metadata() else { return };
    let tm = file.find("tm").unwrap();
    assert_eq!(tm.kind(), MetaKind::Struct);
    assert_eq!(tm.fields().unwrap()[0], ("tm_sec".into(), Type::Int));
}

#[test]
fn records_take_their_typedef_name() {
    let Some(file) = metadata() else { return };
    for (typedef, tag) in platform::TYPEDEFS {
        let meta = file
            .find(typedef)
            .unwrap_or_else(|| panic!("{typedef} not found by its typedef name"));
        assert_eq!(meta.kind(), MetaKind::Struct);
        assert_eq!(meta.name(), *tag);
        assert_eq!(file.find_global(tag).expect(tag).js_name(), *typedef);
    }
    // a typedef next to its definition was already the name
    assert_eq!(file.find("div_t").unwrap().kind(), MetaKind::Struct);
    // no typedef: the tag
    assert_eq!(file.find("tm").unwrap().name(), "tm");
}

#[test]
fn vars_and_constants() {
    let Some(file) = metadata() else { return };
    let stdout = file.find("stdout").unwrap();
    assert_eq!(stdout.kind(), MetaKind::Var);
    assert!(matches!(stdout.var_type().unwrap(), Type::Pointer(_)));
}

#[test]
fn record_layouts_and_const_strings() {
    let Some(file) = metadata() else { return };
    let tm = file.find("tm").unwrap().record_layout().unwrap();
    assert_eq!((tm.size, tm.align), (56, 8));
    assert_eq!(tm.fields[1].offset_bits, 32);
    assert_eq!(tm.fields[9].offset_bits, 320); // tm_gmtoff after tm_isdst + padding

    assert_eq!(file.find("div_t").unwrap().record_layout().unwrap().size, 8);

    let with_bits = file
        .iter()
        .filter_map(|m| m.record_layout())
        .find(|l| l.fields.iter().any(|f| f.bit_width > 0))
        .expect("some record with bitfields");
    assert!(with_bits.fields.iter().all(|f| f.bit_width <= 64));

    let name = file.find("gai_strerror").unwrap();
    assert_eq!(name.signature().unwrap()[0], Type::ConstCString);
    let dup = file.find("strdup").unwrap();
    assert_eq!(dup.signature().unwrap()[0], Type::CString);
}

fn same(a: &nativescript_metadata::Meta, b: &nativescript_metadata::Meta) {
    assert_eq!(a.kind(), b.kind());
    assert_eq!(a.js_name(), b.js_name());
    assert_eq!(a.name(), b.name());
    assert_eq!(a.demangled_name(), b.demangled_name());
    assert_eq!(a.flags(), b.flags());
    assert_eq!(a.module().name(), b.module().name());
    assert_eq!(
        a.module().libraries().map(|l| l.name()).collect::<Vec<_>>(),
        b.module().libraries().map(|l| l.name()).collect::<Vec<_>>()
    );
    assert_eq!(a.signature(), b.signature(), "{}", a.js_name());
    assert_eq!(a.var_type(), b.var_type(), "{}", a.js_name());
    assert_eq!(a.js_code(), b.js_code());
    assert_eq!(a.fields(), b.fields(), "{}", a.js_name());
    assert_eq!(a.record_layout(), b.record_layout(), "{}", a.js_name());
}

#[test]
fn unfiltered_copy_is_identical() {
    use nativescript_metadata::filter::{filter, Filter};
    let Some(file) = metadata() else { return };
    let (bytes, stats) = filter(&file, &Filter::new(None, None));
    let copy = MetaFile::from_vec(bytes).unwrap();
    assert_eq!(stats.kept, stats.declarations);
    assert_eq!(copy.iter().count(), file.iter().count());
    for meta in file.iter() {
        let found = copy.find(meta.js_name()).expect(meta.js_name());
        // duplicate js names resolve to the first, like the source
        same(&file.find(meta.js_name()).unwrap(), &found);
        assert!(copy.find_native(meta.name()).is_some(), "{}", meta.name());
    }
}

#[test]
fn every_declaration_has_its_native_name() {
    let Some(file) = metadata() else { return };
    for meta in file.iter() {
        let found = file.find_native(meta.name()).expect(meta.name());
        assert_eq!(found.name(), meta.name());
    }
}

/// Records used by the kept declarations are kept.
fn check_records(small: &MetaFile) {
    for meta in small.iter() {
        for ty in meta.signature().unwrap_or_default() {
            if let Type::Pointer(inner) = ty {
                if let Type::Struct(name) = *inner {
                    assert!(small.find(&name).is_some(), "{name} missing");
                }
            }
        }
    }
}
