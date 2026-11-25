//! Guards the queries against SurrealDB's planner trap: a `WHERE` whose values are only known
//! when the statement runs never reaches an index, so the table is read whole every time. That is
//! every `WHERE` inside a `FOR` on what the loop binds, and every `WHERE` inside a function body,
//! which is planned once, before its arguments are known (`surrealdb-core` `Planner::body_scope`).
//! Deleting a title with ACU once took 12 minutes this way. Top-level statements (inside `IF`
//! blocks and transactions too) see their parameters and `LET`s and use the indexes. So: read at
//! the top level and pass the result to the function or the loop, or read through the graph
//! (`$item->project_acu`) or a record or list in a variable (`FROM $rows`). A read that must stay
//! (a rare path that reads its own writes row by row) is marked with a `-- scan-ok: <why>` comment
//! on one of the three lines above it.

use std::{collections::HashSet, fs, path::Path};

/// A `.surql` file of the crate.
struct Source {
    path: String,
    original: String,
}

fn sources(dir: &Path, out: &mut Vec<Source>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "surql") {
            let original = fs::read_to_string(&path).unwrap();
            out.push(Source { path: path.display().to_string(), original });
        }
    }
}

/// Comments and the inside of strings become spaces, so braces and words in them do not count.
fn blank(text: &str) -> Vec<u8> {
    let mut code = text.as_bytes().to_vec();
    let mut at = 0;
    while at < code.len() {
        match code[at] {
            b'-' if code.get(at + 1) == Some(&b'-') => {
                while at < code.len() && code[at] != b'\n' {
                    code[at] = b' ';
                    at += 1;
                }
            }
            quote @ (b'"' | b'\'') => {
                at += 1;
                while at < code.len() && code[at] != quote {
                    if code[at] == b'\\' {
                        code[at] = b' ';
                        at += 1;
                    }
                    if code[at] != b'\n' {
                        code[at] = b' ';
                    }
                    at += 1;
                }
                at += 1;
            }
            _ => at += 1,
        }
    }
    code
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Offsets where the whole word `word` starts (case-insensitive).
fn words<'a>(code: &'a [u8], word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let word = word.as_bytes();
    (0..code.len().saturating_sub(word.len() - 1))
        .filter(move |&at| code[at..at + word.len()].eq_ignore_ascii_case(word) && (at == 0 || !is_word(code[at - 1])) && code.get(at + word.len()).is_none_or(|&next| !is_word(next)))
}

/// The offset just past the bracket that closes the one at `open`.
fn closing(code: &[u8], open: usize) -> usize {
    let mut depth = 0i32;
    for (at, &byte) in code.iter().enumerate().skip(open) {
        match byte {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// The first `{` after `from` outside any parenthesis or bracket.
fn block_start(code: &[u8], from: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (at, &byte) in code.iter().enumerate().skip(from) {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'{' if depth == 0 => return Some(at),
            _ => {}
        }
    }
    None
}

/// The bodies of the `FOR` loops of a file.
fn loops(code: &[u8]) -> Vec<(usize, usize)> {
    words(code, "FOR").filter_map(|at| block_start(code, at).map(|open| (open, closing(code, open)))).collect()
}

/// `DEFINE FUNCTION … fn::name(…) … { body }`: name and body.
fn functions(code: &[u8]) -> Vec<(String, (usize, usize))> {
    words(code, "FUNCTION")
        .filter_map(|at| {
            let rest = String::from_utf8_lossy(&code[at..]);
            let name_at = rest.find("fn::")? + 4;
            let name: String = rest[name_at..].chars().take_while(|&c| c.is_alphanumeric() || c == '_').collect();
            let open = block_start(code, at + name_at)?;
            Some((name, (open, closing(code, open))))
        })
        .collect()
}

/// Every `{ … }` of a file: blocks, and object literals, which hold no `LET` and so never count.
fn braces(code: &[u8]) -> Vec<(usize, usize)> {
    (0..code.len()).filter(|&at| code[at] == b'{').map(|open| (open, closing(code, open))).collect()
}

/// The variables a `LET` binds in `code[start..end]`, with where each is bound.
fn lets(code: &[u8], (start, end): (usize, usize)) -> Vec<(usize, String)> {
    words(&code[..end], "LET")
        .filter(|&at| at >= start)
        .filter_map(|at| {
            let rest = &code[at + 3..end];
            let dollar = rest.iter().position(|&byte| byte == b'$')?;
            let name: String = rest[dollar + 1..].iter().take_while(|&&byte| is_word(byte)).map(|&byte| byte as char).collect();
            Some((at, name))
        })
        .collect()
}

/// Reads and writes over a bare table with a `WHERE` inside `range`: (offset of the statement,
/// its `WHERE` clause as a range).
fn table_reads(code: &[u8], (start, end): (usize, usize)) -> Vec<(usize, (usize, usize))> {
    let mut out = Vec::new();
    for keyword in ["FROM", "UPDATE", "DELETE"] {
        for at in words(&code[..end], keyword).filter(|&at| at >= start) {
            let mut target = at + keyword.len();
            while code[target].is_ascii_whitespace() {
                target += 1;
            }
            if keyword == "DELETE" && code[target..].starts_with(b"FROM") {
                continue; // counted by its FROM
            }
            // A variable, a record, a subquery or a graph path: no table scan.
            if !is_word(code[target]) || code[target].is_ascii_digit() {
                continue;
            }
            let mut name_end = target;
            while name_end < code.len() && (is_word(code[name_end]) || code[name_end] == b':') {
                name_end += 1;
            }
            if code[target..name_end].contains(&b':') || code[name_end..].starts_with(b"->") || code[name_end..].starts_with(b"<-") {
                continue;
            }
            // The statement runs to its `;` or to the bracket that holds it.
            let mut depth = 0i32;
            let mut stop = name_end;
            while stop < end {
                match code[stop] {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' if depth == 0 => break,
                    b')' | b']' | b'}' => depth -= 1,
                    b';' if depth == 0 => break,
                    _ => {}
                }
                stop += 1;
            }
            if let Some(clause) = words(&code[name_end..stop], "WHERE").next() {
                out.push((at, (name_end + clause, stop)));
            }
        }
    }
    out
}

/// The reads of `text` that no index serves, as (line, text of that line), unless marked: any
/// `WHERE` over a table inside a `FOR` or a function, and one inside any other block (`IF`,
/// `ELSE`) that names a variable a `LET` of that block bound before it, since a block is planned
/// whole before it runs.
fn offenders(text: &str) -> Vec<(usize, String)> {
    let code = blank(text);
    let lines: Vec<&str> = text.lines().collect();
    let ranges = loops(&code).into_iter().chain(functions(&code).into_iter().map(|(_, body)| body));
    let mut reads: Vec<usize> = ranges.flat_map(|range| table_reads(&code, range)).map(|(at, _)| at).collect();
    for block in braces(&code) {
        let bound = lets(&code, block);
        if bound.is_empty() {
            continue;
        }
        for (at, (clause, stop)) in table_reads(&code, block) {
            let named = |name: &str| words(&code[clause..stop], &format!("${name}")).next().is_some();
            if bound.iter().any(|(bound_at, name)| *bound_at < at && named(name)) {
                reads.push(at);
            }
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for at in reads {
        let line = text[..at].bytes().filter(|&byte| byte == b'\n').count() + 1;
        let marked = lines[line.saturating_sub(4)..line].iter().any(|text| text.contains("scan-ok:"));
        if seen.insert(at) && !marked {
            out.push((line, lines[line - 1].trim().to_owned()));
        }
    }
    out
}

#[test]
fn the_guard_tells_indexed_reads_from_scans() {
    let lines = |text: &str| offenders(text).into_iter().map(|(line, _)| line).collect::<Vec<_>>();
    let text = "SELECT * FROM item WHERE key = $key;
        IF $x { LET $y = SELECT * FROM item WHERE key = $key; };
        FOR $row IN $rows {
          UPDATE item SET a = 1 WHERE key = $row.key;
          LET $acu = SELECT * FROM $row.id->project_acu WHERE out = $x;
          LET $one = SELECT * FROM $rows WHERE key = $row.key;
          -- scan-ok: rare
          DELETE item WHERE key = $row.key;
        };
        DEFINE FUNCTION OVERWRITE fn::f($key: string) {
          RETURN (SELECT VALUE id FROM item WHERE key = $key)[0];
        };
        DEFINE FUNCTION OVERWRITE fn::g($id: record<item>) {
          RETURN SELECT * FROM $id->project_acu WHERE out = NONE;
        };
        LET $top = 1;
        IF $x { LET $k = 1; LET $z = SELECT * FROM item WHERE key = $k AND a = $top; };
        IF $x { LET $z = SELECT * FROM item WHERE key = $top; };
        LET $object = { a: 1, b: SELECT * FROM item WHERE key = $top };
";
    assert_eq!(lines(text), vec![4, 11, 17]);
    assert!(
        lines(
            "-- FOR x IN y { SELECT * FROM item WHERE a = 1 }
SELECT 1;"
        )
        .is_empty(),
        "comments are skipped"
    );
}

#[test]
fn no_table_reads_with_where_inside_loops_or_functions() {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    assert!(files.len() > 30, "the .surql files were not found");
    let found: Vec<String> = files.iter().flat_map(|source| offenders(&source.original).into_iter().map(|(line, text)| format!("{}:{line}: {text}", source.path))).collect();
    assert!(
        found.is_empty(),
        "a WHERE over a table inside a FOR, a function, or on a LET of its own block reads the whole \
         table every time: compute its values in top-level LETs and pass the result, use the graph, \
         or, for a rare path that must see its own writes, mark it `-- scan-ok: <why>`\n{}",
        found.join("\n")
    );
}
