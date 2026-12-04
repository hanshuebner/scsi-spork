//! The TOML reader of `spork.toml` (docs/requirements/configuration-files.md,
//! SCF-1, SCF-5, SCF-40).

use spork_config::toml::{Document, Error, ErrorKind, Value};

/// The document in a leaked copy of `text`, with its syntax errors.
fn parse(text: &str) -> (Document<'static>, Vec<Error>) {
    let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
    let mut errors = Vec::new();
    let doc = Document::parse(buf, |e| errors.push(e));
    (doc, errors)
}

fn show(v: &Value<'_>) -> String {
    match v {
        Value::Str(s) => format!("{:?}", String::from_utf8_lossy(s)),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Float => "float".into(),
        Value::Table(t) => {
            let items: Vec<String> = t
                .iter()
                .map(|(k, v, _)| format!("{} = {}", String::from_utf8_lossy(k), show(&v)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
        Value::Array(a) => {
            let items: Vec<String> = a.iter().map(|(v, _)| show(&v)).collect();
            format!("[{}]", items.join(", "))
        }
    }
}

/// Every entry as `path = value @line`.
fn entries(doc: &Document<'_>) -> Vec<String> {
    doc.entries()
        .map(|e| format!("{} = {} @{}", e.path, show(&e.value), doc.line(e.pos)))
        .collect()
}

#[test]
fn scf_40_tables_keys_and_scalars() {
    let (doc, errors) = parse(
        "# comment\n\
         top = 1\n\
         [system]\n\
         selection-delay = \"400us\" # trailing\n\
         debug = true\n\
         \"quoted key\" = 'literal \\n'\n\
         [device.3]\n\
         lun.0.image = \"HD3.img\"\n\
         [ device . \"4\" ]\n\
         block-size = 0x200\n\
         n = [1_000, -2, +3, 0o17, 0b101]\n\
         f = [1.5, 1e3, -inf, nan]\n",
    );
    assert_eq!(errors, []);
    assert_eq!(
        entries(&doc),
        [
            "top = 1 @2",
            "system.selection-delay = \"400us\" @4",
            "system.debug = true @5",
            "system.quoted key = \"literal \\\\n\" @6",
            "device.3.lun.0.image = \"HD3.img\" @8",
            "device.4.block-size = 512 @10",
            "device.4.n = [1000, -2, 3, 15, 5] @11",
            "device.4.f = [float, float, float, float] @12",
        ]
    );
}

#[test]
fn scf_40_inline_tables_flatten_into_paths() {
    let (doc, errors) = parse(
        "[device]\n\
         3 = { type = \"cdrom\", lun = { 0 = { image = \"a.iso\" } }, quirks = [\"apple\"] }\n\
         4.type = \"tape\"\n\
         empty = {}\n\
         [[array]]\n\
         x = 1\n",
    );
    assert_eq!(errors, []);
    let e: Vec<_> = doc.entries().collect();
    assert_eq!(
        entries(&doc),
        [
            "device.3.type = \"cdrom\" @2",
            "device.3.lun.0.image = \"a.iso\" @2",
            "device.3.quirks = [\"apple\"] @2",
            "device.4.type = \"tape\" @3",
            "array.x = 1 @6",
        ]
    );
    assert!(e[4].array_table && !e[3].array_table);
}

#[test]
fn scf_40_escapes_are_decoded_in_place() {
    let (doc, errors) = parse(
        "a = \"tab\\there \\\"q\\\" back\\\\slash \\u00e9 \\U0001F600\"\n\
         \"k\\u0065y\" = 1\n\
         b = [\"x\\ny\", 'raw\\n']\n\
         after = 2\n",
    );
    assert_eq!(errors, []);
    let a = doc.get(&["a"]).unwrap();
    assert_eq!(
        a.value,
        Value::Str("tab\there \"q\" back\\slash \u{e9} \u{1F600}".as_bytes())
    );
    assert!(doc.get(&["key"]).is_some());
    assert_eq!(
        entries(&doc)[2..],
        ["b = [\"x\\ny\", \"raw\\\\n\"] @3", "after = 2 @4"]
    );
}

#[test]
fn scf_40_multi_line_strings_keep_line_numbers() {
    let (doc, errors) = parse(
        "a = \"\"\"\n\
         one\\tx\n\
         two \\\n\
         \x20  three\"\"\"\n\
         b = '''\n\
         raw \\n ''line'''\n\
         c = \"\"\"plain \"quoted\" \"\"\"\"\n\
         d = \"\"\"\"\"\"\n\
         e = 5\n",
    );
    assert_eq!(errors, []);
    assert_eq!(
        doc.get(&["a"]).unwrap().value,
        Value::Str(b"one\tx\ntwo three")
    );
    assert_eq!(
        doc.get(&["b"]).unwrap().value,
        Value::Str(b"raw \\n ''line")
    );
    assert_eq!(
        doc.get(&["c"]).unwrap().value,
        Value::Str(b"plain \"quoted\" \"")
    );
    assert_eq!(doc.get(&["d"]).unwrap().value, Value::Str(b""));
    let e = doc.get(&["e"]).unwrap();
    assert_eq!(doc.line(e.pos), 9);
}

#[test]
fn scf_5_bom_and_crlf() {
    let (doc, errors) =
        parse("\u{feff}[system]\r\ndebug = true\r\nx = \"\"\"a\r\nb\\t\"\"\"\r\ny = 1\r\n");
    assert_eq!(errors, []);
    assert_eq!(
        entries(&doc),
        [
            "system.debug = true @2",
            "system.x = \"a\\nb\\t\" @3",
            "system.y = 1 @5"
        ]
    );
}

fn kinds(errors: &[Error]) -> Vec<(u32, u32, ErrorKind)> {
    errors.iter().map(|e| (e.line, e.col, e.kind)).collect()
}

#[test]
fn scf_40_errors_have_line_and_column_and_skip_the_statement() {
    let (doc, errors) = parse(
        "[system]\n\
         a = \n\
         b = 1979-05-27\n\
         c = 07:32:00\n\
         d = 1 2\n\
         e = \"open\n\
         f = \"bad \\q escape\"\n\
         g = 012\n\
         h = yes\n\
         i = [1, 2\n\
         j = { x = 1,\n\
         k = 9223372036854775808\n\
         l = \"tab\\tok\" x\n\
         ok = 1\n",
    );
    assert_eq!(
        kinds(&errors),
        [
            (2, 5, ErrorKind::ExpectedValue),
            (3, 5, ErrorKind::DateTime),
            (4, 5, ErrorKind::DateTime),
            (5, 7, ErrorKind::ExpectedNewline),
            (6, 5, ErrorKind::UnterminatedString),
            (7, 10, ErrorKind::InvalidEscape),
            (8, 5, ErrorKind::InvalidNumber),
            (9, 5, ErrorKind::InvalidValue),
            (11, 1, ErrorKind::ExpectedComma),
            (12, 5, ErrorKind::IntegerOverflow),
            (13, 15, ErrorKind::ExpectedNewline),
        ]
    );
    assert_eq!(entries(&doc), ["system.ok = 1 @14"]);
}

#[test]
fn scf_40_a_broken_table_header_skips_its_entries() {
    let (doc, errors) = parse("[system]\na = 1\n[device.3\nb = 2\n[web]\nc = 3\n");
    assert_eq!(kinds(&errors), [(3, 10, ErrorKind::ExpectedBracket)]);
    assert_eq!(entries(&doc), ["system.a = 1 @2", "web.c = 3 @6"]);
}

#[test]
fn scf_40_line_numbers_survive_a_blanked_multi_line_string() {
    // Columns on the line a decoded multi-line string ends on count from
    // the end of the string.
    let (doc, errors) = parse("a = [\"\"\"x\\t\n\n\"\"\", ]] \nb = 1\n");
    assert_eq!(kinds(&errors), [(3, 6, ErrorKind::ExpectedNewline)]);
    assert_eq!(entries(&doc), ["b = 1 @4"]);
}

#[test]
fn scf_40_control_characters_and_nesting_limits() {
    let (_, errors) =
        parse("a = \"x\u{1}\"\n# c\u{7f}\nb = [[[[[[[[[1]]]]]]]]]\n[a.b.c.d.e.f.g.h.i]\n");
    assert_eq!(
        kinds(&errors),
        [
            (1, 7, ErrorKind::ControlCharacter),
            (2, 4, ErrorKind::ControlCharacter),
            (3, 13, ErrorKind::TooDeep),
            (4, 18, ErrorKind::TooDeep),
        ]
    );
}

#[test]
fn scf_5_files_of_16_kib() {
    let mut text = String::from("[system]\n");
    let mut n = 0;
    while text.len() < 16 * 1024 - 40 {
        text.push_str(&format!("key-{n} = \"value \\t {n}\" # c\n"));
        n += 1;
    }
    text.push_str("last = 1\n");
    let (doc, errors) = parse(&text);
    assert_eq!(errors, []);
    assert_eq!(doc.entries().count(), n + 1);
    let last = doc.get(&["system", "last"]).unwrap();
    assert_eq!(doc.line(last.pos) as usize, n + 2);
    assert_eq!(
        doc.get(&["system", "key-7"]).unwrap().value,
        Value::Str(b"value \t 7")
    );
}
