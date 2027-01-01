use super::{check_records, metadata, same};
use nativescript_metadata::filter::{filter, Filter};
use nativescript_metadata::{MetaFile, MetaKind};

pub const METADATA: &str = "target/metadata/{arch}/metadata.bin";
pub const GENERATOR: &str = "harmonyos/scripts/generate-metadata.sh";
pub const LIBC: &[&str] = &["libc.so"];
/// struct ImagePacker_Opts_ { ... }; typedef struct ImagePacker_Opts_ ImagePacker_Opts;
pub const TYPEDEFS: &[(&str, &str)] = &[
    ("ImagePacker_Opts", "ImagePacker_Opts_"),
    ("Image_MimeType", "Image_String"),
];

#[test]
fn records() {
    let Some(file) = metadata() else { return };
    let event = file.find("epoll_event").unwrap();
    assert_eq!(event.kind(), MetaKind::Struct);
    let fields = event.fields().unwrap();
    assert_eq!((&*fields[0].0, &*fields[1].0), ("events", "data"));
}

#[test]
fn enums() {
    let Some(file) = metadata() else { return };
    let level = file.find("ArkUI_ColorStrategy").unwrap();
    assert_eq!(level.kind(), MetaKind::JsCode);
    assert!(level.js_code().unwrap().starts_with("__tsEnum({"));

    let average = file.find("ARKUI_COLOR_STRATEGY_AVERAGE").unwrap();
    assert_eq!(average.js_code(), Some("1"));
}

#[test]
fn filter_keeps_referenced_records() {
    let Some(file) = metadata() else { return };
    if file.find("OH_ArkUI_GetNodeContentFromNapiValue").is_none() {
        return;
    }
    let (bytes, stats) = filter(
        &file,
        &Filter::new(
            Some("arkui:OH_ArkUI_NodeUtils_*\nlibc:str*"),
            Some("libc:strlen"),
        ),
    );
    let small = MetaFile::from_vec(bytes).unwrap();
    assert!(stats.kept < stats.declarations / 10);
    assert!(stats.dependencies > 0);
    for name in [
        "OH_ArkUI_NodeUtils_GetLayoutSize",
        "strdup",
        "OH_ArkUI_GetNodeContentFromNapiValue",
    ] {
        same(&file.find(name).unwrap(), &small.find(name).unwrap());
    }
    assert!(small.find("strlen").is_none());
    assert!(small.find("printf").is_none());
    // ArkUI_IntSize from OH_ArkUI_NodeUtils_GetLayoutSize's signature
    check_records(&small);
}
