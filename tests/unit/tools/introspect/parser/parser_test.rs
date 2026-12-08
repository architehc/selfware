use super::*;

#[test]
fn test_parse_rust_function() {
    // Sample Rust input for parser coverage — the body content is irrelevant.
    let code = r#"
pub async fn process_data(input: String) -> Result<(), Error> {
    Ok(())
}
"#;
    let parsed = parse_rust(code);
    assert!(!parsed.symbols.is_empty());

    let func = &parsed.symbols[0];
    assert_eq!(func.name, "process_data");
    assert!(func.signature.contains("process_data"));
}

#[test]
fn test_parse_python_class() {
    let code = r#"
class DataProcessor:
    def process(self, data: str) -> dict:
        return {}
"#;
    let parsed = parse_python(code);
    assert!(!parsed.symbols.is_empty());

    let has_class = parsed.symbols.iter().any(|s| s.kind == SymbolKind::Class);
    assert!(has_class);
}

#[test]
fn test_extract_signatures() {
    let code = r#"
pub fn public_fn() {}
fn private_fn() {}
pub struct PublicStruct;
"#;
    let parsed = parse_rust(code);
    let sigs = extract_signatures(&parsed);

    // Should only get public items
    assert_eq!(sigs.len(), 2);
    assert!(sigs
        .iter()
        .all(|s| matches!(s.visibility, Visibility::Public)));
}

#[test]
fn test_parse_rust_extracts_module_doc_without_leading_space() {
    let code = "//! Top-level module documentation\n//! Second line\npub fn f() {}\n";
    let parsed = parse_rust(code);
    let doc = parsed.module_doc.expect("module_doc should be extracted");
    assert!(doc.contains("Top-level module documentation"));
    assert!(doc.contains("Second line"));
}

#[test]
fn test_rust_span_ignores_braces_and_semicolons_in_strings_comments_and_chars() {
    let code = r##"pub fn tricky<'a>(input: &'a str) -> &'a str {
    let close_in_str = "} ; {";
    let raw = r#"
pub fn fake_inside_raw_string() {
}
"#;
    let ch_brace = '}';
    let ch_quote = '\'';
    // } ; trailing line comment
    /* outer /* nested } ; */ still comment } */
    input
}
"##;
    let parsed = parse_rust(code);
    assert_eq!(parsed.symbols.len(), 1, "{:?}", parsed.symbols);
    let func = &parsed.symbols[0];
    assert_eq!(func.name, "tricky");
    assert_eq!(func.line_start, 1);
    assert_eq!(func.line_end, Some(12));
}

#[test]
fn test_typescript_span_ignores_braces_in_template_literals_and_comments() {
    let code = r#"export function renderCard(title: string): string {
    // } comment brace
    const tpl = `header } ${title} footer`;
    const quoted = "}";
    return tpl + quoted;
}
"#;
    let parsed = parse(code, Language::TypeScript);
    assert_eq!(parsed.symbols.len(), 1, "{:?}", parsed.symbols);
    let func = &parsed.symbols[0];
    assert_eq!(func.name, "renderCard");
    assert_eq!(func.line_start, 1);
    assert_eq!(func.line_end, Some(6));
}

#[test]
fn test_utf8_comments_in_rust_and_typescript_never_panic_on_char_boundaries() {
    let rust_parsed = parse_rust("pub fn foo() -> // é");
    assert_eq!(rust_parsed.symbols.len(), 1, "{:?}", rust_parsed.symbols);
    assert_eq!(rust_parsed.symbols[0].name, "foo");
    assert_eq!(rust_parsed.symbols[0].signature, "fn foo()");

    let rust_block = parse_rust("pub fn bar() -> /* café */ i32 { 1 }");
    assert_eq!(rust_block.symbols.len(), 1, "{:?}", rust_block.symbols);
    assert_eq!(rust_block.symbols[0].name, "bar");
    assert!(rust_block.symbols[0].signature.contains("i32"));

    let ts_parsed = parse("export function f(): // é", Language::TypeScript);
    assert_eq!(ts_parsed.symbols.len(), 1, "{:?}", ts_parsed.symbols);
    assert_eq!(ts_parsed.symbols[0].name, "f");
    assert_eq!(ts_parsed.symbols[0].signature, "function f()");

    let ts_block = parse(
        "export function g(): /* café */ string { return 'ok'; }",
        Language::TypeScript,
    );
    assert_eq!(ts_block.symbols.len(), 1, "{:?}", ts_block.symbols);
    assert_eq!(ts_block.symbols[0].name, "g");
    assert!(ts_block.symbols[0].signature.contains("string"));
}

#[test]
fn test_parse_python_ignores_docstrings_and_comments() {
    let code = r#"
"""
Module docstring with fake definitions:
import fake_docstring_import
class FakeDocstringClass:
    pass
def fake_docstring_fn(x):
    return x
"""
# import fake_comment_import
# def fake_comment_fn():
# class FakeCommentClass:

import os

class RealProcessor:
    '''
    def fake_single_quote_doc():
        pass
    '''
    def process(self, data: str = "def fake_in_str():") -> dict:
        return {}
"#;
    let parsed = parse_python(code);
    let import_paths: Vec<&str> = parsed.imports.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(import_paths, vec!["os"], "{import_paths:?}");

    let symbol_names: Vec<&str> = parsed.symbols.iter().map(|s| s.name.as_str()).collect();
    assert!(symbol_names.contains(&"RealProcessor"), "{symbol_names:?}");
    assert!(symbol_names.contains(&"process"), "{symbol_names:?}");
    assert!(
        !symbol_names
            .iter()
            .any(|n| n.starts_with("fake") || n.starts_with("Fake")),
        "docstring/comment fakes must not be parsed as symbols: {symbol_names:?}"
    );
}

#[test]
fn test_parse_rust_matches_all_function_qualifiers() {
    let code = r#"
unsafe fn raw_unsafe() {}
pub unsafe fn pub_unsafe() {}
pub(crate) const unsafe fn const_unsafe() -> usize { 1 }
async unsafe fn async_then_unsafe() {}
unsafe async fn unsafe_then_async() {}
extern "C" fn c_abi() {}
pub unsafe extern "C-unwind" fn pub_unsafe_c_unwind() {}
extern fn default_abi() {}
default fn spec_default() {}
pub default async fn pub_default_async() {}
"#;
    let parsed = parse_rust(code);
    let names: Vec<&str> = parsed
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Function)
        .map(|s| s.name.as_str())
        .collect();
    for expected in [
        "raw_unsafe",
        "pub_unsafe",
        "const_unsafe",
        "async_then_unsafe",
        "unsafe_then_async",
        "c_abi",
        "pub_unsafe_c_unwind",
        "default_abi",
        "spec_default",
        "pub_default_async",
    ] {
        assert!(
            names.contains(&expected),
            "expected {expected} to be parsed as Function, got {names:?}"
        );
    }
}

#[test]
fn test_parse_rust_nested_generics_nested_parens_unsafe_trait_and_enums() {
    let code = r#"
pub fn nested_generics<T: AsRef<str>, I: Iterator<Item = Result<u8, Error>>>(
    item: T,
    iter: I,
    cb: impl Fn(i32) -> Result<bool, Error>,
) -> Result<Vec<u8>, Error> {
    let _ = (item, iter, cb);
    Ok(Vec::new())
}

pub unsafe trait UnsafeMarker {}
pub auto trait AutoMarker {}
pub enum SampleEnum {
    Alpha,
    Beta(u32),
}
pub struct SampleStruct;
"#;
    let parsed = parse_rust(code);
    assert!(!parsed.partial, "{parsed:?}");

    let by_name = |name: &str| {
        parsed
            .symbols
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing {name} in {:?}", parsed.symbols))
    };

    let func = by_name("nested_generics");
    assert_eq!(func.kind, SymbolKind::Function);
    assert!(
        func.signature
            .contains("cb: impl Fn(i32) -> Result<bool, Error>"),
        "nested parameter parens must not truncate signature: {}",
        func.signature
    );
    assert!(
        func.signature.contains("-> Result<Vec<u8>, Error>"),
        "return type must be preserved: {}",
        func.signature
    );

    assert_eq!(by_name("UnsafeMarker").kind, SymbolKind::Trait);
    assert_eq!(by_name("AutoMarker").kind, SymbolKind::Trait);

    let en = by_name("SampleEnum");
    assert_eq!(en.kind, SymbolKind::Enum);
    assert_eq!(en.signature, "enum SampleEnum");

    let st = by_name("SampleStruct");
    assert_eq!(st.kind, SymbolKind::Struct);
    assert_eq!(st.signature, "struct SampleStruct");
}

#[test]
fn test_parse_rust_sets_partial_when_declaration_fails_extraction() {
    let unclosed_generic = "pub fn broken_generic<T: AsRef<str>(x: T) {}\n";
    let parsed_gen = parse_rust(unclosed_generic);
    assert!(
        parsed_gen.partial,
        "unclosed generic must mark partial: {parsed_gen:?}"
    );

    let split_fn = "pub fn\nsplit_name() {}\n";
    let parsed_split = parse_rust(split_fn);
    assert!(!parsed_split.partial, "{parsed_split:?}");
    assert_eq!(parsed_split.symbols.len(), 1);
    assert_eq!(parsed_split.symbols[0].name, "split_name");

    let unclosed_params = "pub fn unclosed_params(x: fn(i32) {}\n";
    let parsed_unclosed = parse_rust(unclosed_params);
    assert!(
        parsed_unclosed.partial,
        "unclosed fn parameter list must mark partial: {parsed_unclosed:?}"
    );
}

#[test]
fn test_parse_typescript_distinguishes_interface_and_type_and_nested_generics() {
    let ts = r#"
export interface Renderable {
    render(): string;
}
export type StringMap = Record<string, Array<string>>;
export function mapItems<T extends Array<string>>(
    items: T,
    proj: (item: string) => number
): Array<number> {
    return [];
}
"#;
    let parsed = parse(ts, Language::TypeScript);
    assert!(!parsed.partial, "{parsed:?}");

    let iface = parsed
        .symbols
        .iter()
        .find(|s| s.name == "Renderable")
        .unwrap();
    assert_eq!(iface.kind, SymbolKind::Trait);
    assert_eq!(iface.signature, "interface Renderable");

    let alias = parsed
        .symbols
        .iter()
        .find(|s| s.name == "StringMap")
        .unwrap();
    assert_eq!(alias.kind, SymbolKind::TypeAlias);
    assert_eq!(alias.signature, "type StringMap");

    let func = parsed
        .symbols
        .iter()
        .find(|s| s.name == "mapItems")
        .unwrap();
    assert_eq!(func.kind, SymbolKind::Function);
    assert!(
        func.signature.contains("proj: (item: string) => number"),
        "{}",
        func.signature
    );
}
