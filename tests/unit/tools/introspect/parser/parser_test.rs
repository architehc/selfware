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

#[test]
fn test_parse_rust_extracts_items_after_same_line_and_multiline_attributes() {
    let code = r#"
#[inline] pub fn hot() -> usize { 1 }
#[inline(always)] #[must_use] pub(crate) async unsafe fn compute<T: Clone>(x: T) -> T { x }
#[derive(Debug, Clone)] pub struct InlineStruct<T>(pub T);
#[derive(Debug)] pub enum InlineEnum { Alpha, Beta }
#[cfg(unix)] pub unsafe trait InlineTrait {}
#[cfg(all(
    unix,
    target_pointer_width = "64"
))] pub fn after_multiline_attr() {}
"#;
    let parsed = parse_rust(code);
    assert!(!parsed.partial, "expected complete parse: {parsed:?}");

    let by_name = |name: &str| {
        parsed
            .symbols
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing {name} in {:?}", parsed.symbols))
    };
    assert_eq!(by_name("hot").kind, SymbolKind::Function);
    assert_eq!(by_name("hot").visibility, Visibility::Public);
    assert_eq!(by_name("compute").kind, SymbolKind::Function);
    assert_eq!(by_name("compute").visibility, Visibility::PublicCrate);
    assert_eq!(by_name("InlineStruct").kind, SymbolKind::Struct);
    assert_eq!(by_name("InlineEnum").kind, SymbolKind::Enum);
    assert_eq!(by_name("InlineTrait").kind, SymbolKind::Trait);
    assert_eq!(by_name("after_multiline_attr").kind, SymbolKind::Function);

    let broken_attr = "#[inline pub fn broken_attr_fn() {}\n";
    let parsed_broken = parse_rust(broken_attr);
    assert!(
        parsed_broken.partial,
        "unclosed attribute must set partial=true: {parsed_broken:?}"
    );
}

#[test]
fn test_parse_typescript_and_javascript_extract_class_declarations() {
    let ts = r#"
class LocalWidget {}
export class ExportedWidget<T extends Array<string>> {}
export default class DefaultWidget extends LocalWidget {}
abstract class AbstractBase {}
export abstract class ExportedAbstractBase {}
declare class AmbientWidget {}
"#;
    for lang in [Language::TypeScript, Language::JavaScript] {
        let parsed = parse(ts, lang);
        assert!(!parsed.partial, "{parsed:?}");
        assert_eq!(parsed.language, lang);
        for expected in [
            "LocalWidget",
            "ExportedWidget",
            "DefaultWidget",
            "AbstractBase",
            "ExportedAbstractBase",
            "AmbientWidget",
        ] {
            let sym = parsed
                .symbols
                .iter()
                .find(|s| s.name == expected)
                .unwrap_or_else(|| panic!("missing {expected} in {:?}", parsed.symbols));
            assert_eq!(sym.kind, SymbolKind::Class);
            assert_eq!(sym.visibility, Visibility::Public);
        }
    }

    let anon_default = "export default class extends Base {}\n";
    let parsed_anon = parse(anon_default, Language::TypeScript);
    assert!(
        parsed_anon.partial,
        "anonymous default class without extractable name must set partial=true: {parsed_anon:?}"
    );
}

#[test]
fn test_parse_generic_preserves_language_and_marks_non_empty_files_partial() {
    let cases = [
        ("main.go", Language::Go, "package main\nfunc main() {}\n"),
        ("App.java", Language::Java, "public class App {}\n"),
        (
            "util.c",
            Language::C,
            "int add(int a, int b) { return a + b; }\n",
        ),
        ("util.cpp", Language::Cpp, "struct Box { int v; };\n"),
        ("Main.kt", Language::Kotlin, "class Main\n"),
        ("user.rb", Language::Ruby, "class User\nend\n"),
        ("index.php", Language::Php, "<?php class Home {}\n"),
        ("App.swift", Language::Swift, "struct App {}\n"),
        ("query.sql", Language::Unknown, "SELECT 1;\n"),
    ];
    for (filename, expected_lang, src) in cases {
        let detected = Language::detect(Path::new(filename), None);
        assert_eq!(detected, expected_lang, "detect failed for {filename}");
        let parsed = parse(src, detected);
        assert_eq!(parsed.language, expected_lang);
        assert!(
            parsed.partial,
            "non-empty {filename} ({expected_lang:?}) must not return empty symbols with partial=false"
        );

        let empty = parse("   \n\t\n", detected);
        assert_eq!(empty.language, expected_lang);
        assert!(
            !empty.partial,
            "whitespace-only {filename} has no omitted symbols"
        );
    }
}

#[test]
fn test_parse_rust_brace_attributes_on_same_line_and_params_do_not_truncate_spans() {
    let code = r#"#[tracing::instrument(fields(id = { 42 }))] pub fn hot(#[attr(meta = { 7 })] x: usize) -> usize {
    let y = x + 1;
    y
}
#[custom_attr { mode: 1 }] pub struct BracedStruct {
    pub count: usize,
}
#[custom_attr { mode: 2 }] pub trait BracedTrait {
    fn compute(&self) -> usize;
}
"#;
    let parsed = parse_rust(code);
    assert!(!parsed.partial, "expected complete parse: {parsed:?}");

    let by_name = |name: &str| {
        parsed
            .symbols
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing {name} in {:?}", parsed.symbols))
    };

    let hot = by_name("hot");
    assert_eq!(hot.line_start, 1);
    assert_eq!(
        hot.line_end,
        Some(4),
        "braces in same-line/param attribute must not close fn span on line 1"
    );

    let st = by_name("BracedStruct");
    assert_eq!(st.line_start, 5);
    assert_eq!(st.line_end, Some(7));

    let tr = by_name("BracedTrait");
    assert_eq!(tr.line_start, 8);
    assert_eq!(tr.line_end, Some(10));
}

#[test]
fn test_parse_typescript_decorated_classes_and_anonymous_default_functions() {
    let decorated = r#"@Injectable() export class AuthService {
    login() {
        return true;
    }
}
@Injectable({ providedIn: "root" }) export default abstract class BaseAuth<T> {
    abstract verify(token: T): boolean;
}
export @sealed class SealedService {}
export default @ns.decorator<string>({ level: 1 }) class NamespacedDecorated {}
@localDecorator class LocalDecorated {}
"#;

    for lang in [Language::TypeScript, Language::JavaScript] {
        let parsed = parse(decorated, lang);
        assert!(
            !parsed.partial,
            "decorated classes must parse cleanly for {lang:?}: {parsed:?}"
        );
        let by_name = |name: &str| {
            parsed
                .symbols
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("missing {name} for {lang:?} in {:?}", parsed.symbols))
        };

        let auth = by_name("AuthService");
        assert_eq!(auth.kind, SymbolKind::Class);
        assert_eq!(auth.signature, "class AuthService");
        assert_eq!(auth.line_start, 1);
        assert_eq!(auth.line_end, Some(5));

        let base = by_name("BaseAuth");
        assert_eq!(base.kind, SymbolKind::Class);
        assert_eq!(base.signature, "abstract class BaseAuth");
        assert_eq!(base.line_start, 6);
        assert_eq!(base.line_end, Some(8));

        assert_eq!(by_name("SealedService").kind, SymbolKind::Class);
        assert_eq!(by_name("NamespacedDecorated").kind, SymbolKind::Class);
        assert_eq!(by_name("LocalDecorated").kind, SymbolKind::Class);
    }

    for anon_src in [
        "export default function() {\n    return 42;\n}\n",
        "export default function<T>(x: T): T {\n    return x;\n}\n",
        "export default async function() {\n    return 1;\n}\n",
        "export default function*() {\n    yield 1;\n}\n",
    ] {
        for lang in [Language::TypeScript, Language::JavaScript] {
            let parsed = parse(anon_src, lang);
            assert!(
                parsed.partial,
                "anonymous default function must mark partial=true for {lang:?} on:\n{anon_src}\ngot: {parsed:?}"
            );
        }
    }
}

#[test]
fn test_parse_python_same_line_decorators_and_malformed_decorated_headers() {
    let code = r#"@dataclass class Foo:
    x: int = 1
    @staticmethod def foo_method(v: int) -> int:
        return v

@decorator(arg=1) def bar(x: str) -> str:
    mat = (
        lhs
        @ rhs
    )
    return x

@a @b.c[int](flag=True) async def baz():
    return None
"#;

    let parsed = parse(code, Language::Python);
    assert!(
        !parsed.partial,
        "valid same-line Python decorators and infix @ inside parens must parse completely: {parsed:?}"
    );
    let by_name = |name: &str| {
        parsed
            .symbols
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing {name} in {:?}", parsed.symbols))
    };

    let foo = by_name("Foo");
    assert_eq!(foo.kind, SymbolKind::Class);
    assert_eq!(foo.line_start, 1);
    assert_eq!(foo.line_end, Some(4));

    let method = by_name("foo_method");
    assert_eq!(method.kind, SymbolKind::Function);
    assert_eq!(method.line_start, 3);
    assert_eq!(method.line_end, Some(4));

    let bar = by_name("bar");
    assert_eq!(bar.kind, SymbolKind::Function);
    assert_eq!(bar.signature, "def bar(x: str) -> str:");
    assert_eq!(bar.line_start, 6);
    assert_eq!(bar.line_end, Some(11));

    let baz = by_name("baz");
    assert_eq!(baz.kind, SymbolKind::Function);
    assert_eq!(baz.line_start, 13);
    assert_eq!(baz.line_end, Some(14));

    for malformed in [
        "@dataclass class :\n    pass\n",
        "@decorator( def broken():\n    pass\n",
        "@decorator class MissingColon\n    pass\n",
        "@decorator\nclass MissingColon\n    pass\n",
        "@decorator\nx = 42\n",
        "@decorator\n",
        "@a + b def unextracted():\n    pass\n",
    ] {
        let bad = parse(malformed, Language::Python);
        assert!(
            bad.partial,
            "expected partial=true on unextracted decorated Python input:\n{malformed}\ngot: {bad:?}"
        );
    }
}

#[test]
fn test_parse_rust_extracts_impl_type_const_static_and_mod_and_flags_malformed() {
    // 1. Single-item-kind Rust files must extract cleanly with `partial == false`.
    let impl_only = parse_rust("impl Widget {\n    const ID: usize = 1;\n}\n");
    assert!(!impl_only.partial, "{impl_only:?}");
    assert!(impl_only
        .symbols
        .iter()
        .any(|s| s.kind == SymbolKind::Impl && s.name == "Widget" && s.signature == "impl Widget"));

    let trait_impl_only =
        parse_rust("unsafe impl<T: Send + Sync> Marker<T> for Wrapper<T> where T: Clone {}\n");
    assert!(!trait_impl_only.partial, "{trait_impl_only:?}");
    assert_eq!(trait_impl_only.symbols.len(), 1);
    assert_eq!(trait_impl_only.symbols[0].kind, SymbolKind::Impl);
    assert_eq!(trait_impl_only.symbols[0].name, "Wrapper");
    assert_eq!(
        trait_impl_only.symbols[0].signature,
        "impl Marker for Wrapper"
    );

    let type_only = parse_rust("pub type SharedMap<K, V> = std::collections::HashMap<K, V>;\n");
    assert!(!type_only.partial, "{type_only:?}");
    assert_eq!(type_only.symbols.len(), 1);
    assert_eq!(type_only.symbols[0].kind, SymbolKind::TypeAlias);
    assert_eq!(type_only.symbols[0].name, "SharedMap");
    assert_eq!(type_only.symbols[0].visibility, Visibility::Public);
    assert_eq!(type_only.symbols[0].signature, "type SharedMap");

    let const_only = parse_rust("pub(crate) const MAX_RETRIES: usize = 5;\nconst _: () = ();\n");
    assert!(!const_only.partial, "{const_only:?}");
    assert_eq!(const_only.symbols.len(), 2);
    assert!(const_only.symbols.iter().any(|s| {
        s.kind == SymbolKind::Const
            && s.name == "MAX_RETRIES"
            && s.visibility == Visibility::PublicCrate
            && s.signature == "const MAX_RETRIES"
    }));
    assert!(const_only
        .symbols
        .iter()
        .any(|s| s.kind == SymbolKind::Const && s.name == "_"));

    let static_only =
        parse_rust("pub static GLOBAL_TAG: &str = \"v1\";\nstatic mut COUNTER: u64 = 0;\n");
    assert!(!static_only.partial, "{static_only:?}");
    assert_eq!(static_only.symbols.len(), 2);
    assert!(static_only.symbols.iter().any(|s| {
        s.kind == SymbolKind::Static && s.name == "GLOBAL_TAG" && s.signature == "static GLOBAL_TAG"
    }));
    assert!(static_only.symbols.iter().any(|s| {
        s.kind == SymbolKind::Static && s.name == "COUNTER" && s.signature == "static mut COUNTER"
    }));

    let mod_only = parse_rust("pub mod external_mod;\npub(super) mod inline_mod {\n}\n");
    assert!(!mod_only.partial, "{mod_only:?}");
    assert_eq!(mod_only.symbols.len(), 2);
    assert!(mod_only
        .symbols
        .iter()
        .any(|s| s.kind == SymbolKind::Module && s.name == "external_mod"));
    assert!(mod_only.symbols.iter().any(|s| {
        s.kind == SymbolKind::Module
            && s.name == "inline_mod"
            && s.visibility == Visibility::PublicSuper
    }));

    // 2. `const fn` and wrapped `-> impl Iterator` return types must not misfire,
    // and `policy_tests.rs:8488` input keeps `symbols.len() == 2`.
    let wrapped_fn = parse_rust(
        "pub const fn make_iter(\n    f: impl Fn(usize) -> usize,\n) ->\n    impl Iterator<Item = usize>\n{\n    std::iter::empty().map(f)\n}\n",
    );
    assert!(!wrapped_fn.partial, "{wrapped_fn:?}");
    assert_eq!(wrapped_fn.symbols.len(), 1, "{:?}", wrapped_fn.symbols);
    assert_eq!(wrapped_fn.symbols[0].kind, SymbolKind::Function);
    assert_eq!(wrapped_fn.symbols[0].name, "make_iter");

    let policy_fixture = parse_rust(
        "//! Doc comment\nuse std::io;\npub fn run(x: i32) -> i32 {\n    x + 1\n}\npub(crate) struct State {\n    pub v: i32,\n}\n",
    );
    assert!(!policy_fixture.partial);
    assert_eq!(policy_fixture.symbols.len(), 2);

    // 3. Malformed `impl`, `type`, `const`, `static`, and `mod` headers must set `partial = true`.
    for malformed in [
        "impl<T: Broken Widget {}\n",
        "impl {}\n",
        "impl Foo;\n",
        "pub type Broken<T = u32;\n",
        "pub type = u32;\n",
        "pub type MissingSemi = u32\n",
        "pub const BROKEN = 1;\n",
        "pub const ;\n",
        "pub static BROKEN = 0;\n",
        "pub static ;\n",
        "pub mod broken_no_semi\n",
        "pub mod ;\n",
    ] {
        let bad = parse_rust(malformed);
        assert!(
            bad.partial,
            "expected partial=true on malformed Rust item:\n{malformed}\ngot: {bad:?}"
        );
    }
}

#[test]
fn test_parse_typescript_extracts_enum_namespace_and_top_level_const_and_flags_unextracted() {
    let enum_parsed = parse("export enum Color { Red }\n", Language::TypeScript);
    assert!(!enum_parsed.partial, "{enum_parsed:?}");
    assert_eq!(enum_parsed.symbols.len(), 1);
    assert_eq!(enum_parsed.symbols[0].name, "Color");
    assert_eq!(enum_parsed.symbols[0].kind, SymbolKind::Enum);
    assert_eq!(enum_parsed.symbols[0].signature, "enum Color");

    let const_enum = parse(
        "export const enum Flags { None = 0, Read = 1 }\n",
        Language::TypeScript,
    );
    assert!(!const_enum.partial, "{const_enum:?}");
    assert_eq!(const_enum.symbols.len(), 1);
    assert_eq!(const_enum.symbols[0].name, "Flags");
    assert_eq!(const_enum.symbols[0].kind, SymbolKind::Enum);
    assert_eq!(const_enum.symbols[0].signature, "const enum Flags");

    // Value `const` without trailing semicolon (ASI) and parenthesized numeric expression.
    for lang in [Language::TypeScript, Language::JavaScript] {
        let host_parsed = parse("export const HOST = \"localhost\"\n", lang);
        assert!(!host_parsed.partial, "{lang:?}: {host_parsed:?}");
        assert_eq!(host_parsed.symbols.len(), 1);
        assert_eq!(host_parsed.symbols[0].name, "HOST");
        assert_eq!(host_parsed.symbols[0].kind, SymbolKind::Const);
        assert_eq!(host_parsed.symbols[0].signature, "const HOST");

        let port_parsed = parse("export const PORT = (8000 + 80);\n", lang);
        assert!(!port_parsed.partial, "{lang:?}: {port_parsed:?}");
        assert_eq!(port_parsed.symbols.len(), 1);
        assert_eq!(port_parsed.symbols[0].name, "PORT");
        assert_eq!(port_parsed.symbols[0].kind, SymbolKind::Const);
    }

    let ns_parsed = parse(
        "declare const VERSION: string;\nexport namespace Registry.V1 {\n    export const TIMEOUT_MS = 5000;\n    export enum State { Idle, Active }\n}\n",
        Language::TypeScript,
    );
    assert!(!ns_parsed.partial, "{ns_parsed:?}");
    let by_name = |name: &str| {
        ns_parsed
            .symbols
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing {name} in {:?}", ns_parsed.symbols))
    };
    assert_eq!(by_name("VERSION").kind, SymbolKind::Const);
    assert_eq!(by_name("Registry.V1").kind, SymbolKind::Module);
    assert_eq!(by_name("TIMEOUT_MS").kind, SymbolKind::Const);
    assert_eq!(by_name("State").kind, SymbolKind::Enum);

    // Local `const` inside a function body must NOT pollute top-level symbols or set `partial`.
    let fn_with_locals = parse(
        "export function compute(x: number): number {\n    const factor = 2;\n    let acc = x * factor;\n    return acc;\n}\n",
        Language::TypeScript,
    );
    assert!(!fn_with_locals.partial, "{fn_with_locals:?}");
    assert_eq!(fn_with_locals.symbols.len(), 1);
    assert_eq!(fn_with_locals.symbols[0].name, "compute");

    // Destructured / malformed `const`, `enum`, `namespace`, and anonymous default exports set `partial = true`.
    for unextracted in [
        "export const { HOST, PORT } = process.env;\n",
        "const [first, second] = items;\n",
        "export const BROKEN;\n",
        "export const BROKEN = ;\n",
        "export enum Broken;\n",
        "export enum { Red }\n",
        "export namespace ;\n",
        "export default { host: \"localhost\" };\n",
    ] {
        let bad = parse(unextracted, Language::TypeScript);
        assert!(
            bad.partial,
            "expected partial=true on unextracted/malformed TS input:\n{unextracted}\ngot: {bad:?}"
        );
    }
}

#[test]
fn test_parse_rust_same_line_items_unions_lifetimes_and_missing_semicolon_partial() {
    let code = concat!(
        "impl Widget { fn method_a(&self) -> usize { 1 } pub fn method_b(&self) {} }\n",
        "pub fn alpha() {} pub fn beta() {}\n",
        "pub struct UnitA; pub const LIMIT_X: usize = 4;\n",
        "macro_rules! mk_val { () => { 1 }; } pub fn after_macro() {}\n",
        "pub fn with_closure_and_array<T: 'static>(buf: &[u8; 4], p: *const u8) -> &'static str where T: 'static {\n",
        "    let _ = (buf, p, std::iter::once(1).map(|v| { let y = v + 1; y }));\n",
        "    \"ok\"\n",
        "}\n",
        "pub union RawBits { pub bits: u64 }\n",
        "pub unsafe union UnsafeBits { pub raw: u32 }\n",
    );
    let parsed = parse_rust(code);
    assert!(!parsed.partial, "expected complete Rust parse: {parsed:?}");

    let by_name = |name: &str| {
        parsed
            .symbols
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing {name} in {:?}", parsed.symbols))
    };
    assert_eq!(by_name("Widget").kind, SymbolKind::Impl);
    assert_eq!(by_name("method_a").kind, SymbolKind::Function);
    assert_eq!(by_name("method_b").kind, SymbolKind::Function);
    assert_eq!(by_name("alpha").kind, SymbolKind::Function);
    assert_eq!(by_name("beta").kind, SymbolKind::Function);
    assert_eq!(by_name("UnitA").kind, SymbolKind::Struct);
    assert_eq!(by_name("LIMIT_X").kind, SymbolKind::Const);
    assert_eq!(by_name("mk_val").kind, SymbolKind::Macro);
    assert_eq!(by_name("after_macro").kind, SymbolKind::Function);
    assert_eq!(by_name("with_closure_and_array").kind, SymbolKind::Function);

    let raw_union = by_name("RawBits");
    assert_eq!(raw_union.kind, SymbolKind::Struct);
    assert_eq!(raw_union.signature, "union RawBits");
    assert_eq!(raw_union.visibility, Visibility::Public);

    let unsafe_union = by_name("UnsafeBits");
    assert_eq!(unsafe_union.kind, SymbolKind::Struct);
    assert_eq!(unsafe_union.signature, "union UnsafeBits");
    assert_eq!(unsafe_union.visibility, Visibility::Public);

    for malformed in [
        "pub type MissingSemi = i32 pub fn after_missing_semi() {}\n",
        "pub const BAD_CONST: i32 = 1 pub fn after_bad_const() {}\n",
        "pub static BAD_STATIC: i32 = 1\npub fn after_bad_static() {}\n",
        "pub union SemicolonUnion;\n",
    ] {
        let bad = parse_rust(malformed);
        assert!(
            bad.partial,
            "expected partial=true on malformed Rust declaration:\n{malformed}\ngot: {bad:?}"
        );
    }
}

#[test]
fn test_parse_python_semicolon_separated_definitions_and_partial_flags() {
    let py = concat!(
        "def alpha(): pass; def beta(x: int) -> int: return x\n",
        "class First: x = 1; def method(self): pass\n",
        "seed = 1; async def gamma(): return seed\n",
    );
    let parsed = parse(py, Language::Python);
    assert!(
        !parsed.partial,
        "semicolon-separated Python definitions must parse cleanly: {parsed:?}"
    );
    for (name, kind) in [
        ("alpha", SymbolKind::Function),
        ("beta", SymbolKind::Function),
        ("First", SymbolKind::Class),
        ("method", SymbolKind::Function),
        ("gamma", SymbolKind::Function),
    ] {
        let sym = parsed
            .symbols
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing {name} in {:?}", parsed.symbols));
        assert_eq!(sym.kind, kind);
    }

    for malformed_py in [
        "def ok_fn(): pass; def broken(\n",
        "if ready: def unextracted_branch_fn(): pass\n",
    ] {
        let bad = parse(malformed_py, Language::Python);
        assert!(
            bad.partial,
            "expected partial=true on unextracted Python clause:\n{malformed_py}\ngot: {bad:?}"
        );
    }
}
