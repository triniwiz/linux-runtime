use super::{check_records, metadata, same};
use nativescript_metadata::filter::{filter, Filter};
use nativescript_metadata::{MetaFile, MetaKind, Type};

pub const METADATA: &str = "metadata-generator/tests/TestOutput/metadata-{arch}.bin";
pub const GENERATOR: &str = "metadata-generator/tests/test-mdg-executable.sh";
pub const LIBC: &[&str] = &["libc.so.6", "libm.so.6"];
/// typedef struct _GdkRGBA GdkRGBA; ... struct _GdkRGBA { ... };
pub const TYPEDEFS: &[(&str, &str)] = &[
    ("GdkRGBA", "_GdkRGBA"),
    ("graphene_rect_t", "_graphene_rect_t"),
    ("GValue", "_GValue"),
];

#[test]
fn records() {
    let Some(file) = metadata() else { return };
    let gvalue = file.find_global("_GValue").unwrap();
    assert_eq!(gvalue.kind(), MetaKind::Struct);
    let fields = gvalue.fields().unwrap();
    assert_eq!(fields[0].0, "g_type");
    assert_eq!(fields[1].0, "data");
    match &fields[1].1 {
        Type::ConstantArray(2, inner) => {
            assert!(
                matches!(&**inner, Type::AnonymousUnion(f, _) if f.iter().any(|(n, _)| n == "v_pointer"))
            )
        }
        other => panic!("unexpected GValue.data type {other:?}"),
    }

    // struct _GList { gpointer data; GList *next; GList *prev; }
    let list = file.find_global("_GList").unwrap().record_layout().unwrap();
    assert_eq!(list.size, 24);
}

#[test]
fn typedef_tags_are_not_js_names() {
    let Some(file) = metadata() else { return };
    for (_, tag) in TYPEDEFS {
        assert!(file.find(tag).is_none(), "{tag} is not a js name");
    }
}

#[test]
fn enums_and_strings() {
    let Some(file) = metadata() else { return };
    let level = file.find("GLogLevelFlags").unwrap();
    assert_eq!(level.kind(), MetaKind::JsCode);
    assert!(level.js_code().unwrap().starts_with("__tsEnum({"));

    let error = file.find("G_LOG_LEVEL_ERROR").unwrap();
    assert_eq!(error.js_code(), Some("4"));

    let name = file.find("g_get_user_name").unwrap();
    assert_eq!(name.signature().unwrap()[0], Type::ConstCString);
    let dup = file.find("g_strdup").unwrap();
    assert_eq!(dup.signature().unwrap()[0], Type::CString);
}

#[test]
fn filter_keeps_referenced_records() {
    let Some(file) = metadata() else { return };
    if file.find("gtk_widget_snapshot_child").is_none() {
        return;
    }
    let (bytes, stats) = filter(
        &file,
        &Filter::new(
            Some("Gtk:gtk_widget_*\nGLib:G_PRIORITY_*"),
            Some("Gtk:gtk_widget_show"),
        ),
    );
    let small = MetaFile::from_vec(bytes).unwrap();
    assert!(stats.kept < stats.declarations / 10);
    assert!(stats.dependencies > 0);
    same(
        &file.find("gtk_widget_measure").unwrap(),
        &small.find("gtk_widget_measure").unwrap(),
    );
    assert!(small.find("gtk_widget_show").is_none());
    assert!(small.find("gtk_button_new").is_none());
    assert!(small.find("g_signal_connect_data").is_some());
    assert_eq!(
        small.find("G_PRIORITY_DEFAULT").and_then(|m| m.js_code()),
        Some("0")
    );
    // GtkAllocation from gtk_widget_size_allocate's signature
    check_records(&small);
}
