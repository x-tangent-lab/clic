//! C-ABI bridge exposing `clic`'s unified CLI, environment variable,
//! multi-format configuration file, and interactive prompt engine to non-Rust
//! language bindings (Python, Mojo, and any other FFI consumer).

#[cfg(feature = "json")]
mod eval;
#[cfg(feature = "json")]
mod json_out;
#[cfg(feature = "json")]
mod schema;

use std::ffi::{CStr, CString, c_char};

#[cfg(feature = "json")]
use std::collections::VecDeque;
#[cfg(feature = "json")]
use std::io;
#[cfg(feature = "json")]
use std::path::PathBuf;

#[cfg(feature = "json")]
use clic::error::{Error, ErrorKind};
#[cfg(feature = "json")]
use clic::format::ConfigFormat;
#[cfg(feature = "json")]
use clic::format::json::JsonFormat;
#[cfg(feature = "json")]
use clic::prompt::Prompter;
#[cfg(feature = "json")]
use clic::run::run_spec;
#[cfg(feature = "json")]
use clic::tree::{Node, Origin, Scalar};
#[cfg(feature = "json")]
use clic::value::ReadCtx;
#[cfg(feature = "json")]
use clic::{Outcome, ParseOptions};

#[cfg(feature = "json")]
use crate::json_out::JsonVal;

/// Executes `clic`'s full parsing pipeline against a JSON request describing
/// the schema, CLI arguments, environment variables, working directory, and
/// prompting options. Always returns a valid JSON response string.
pub fn run_json(request_json: &str) -> String {
    #[cfg(not(feature = "json"))]
    {
        let _ = request_json;
        error_json_raw(
            "usage",
            clic::exit::USAGE,
            "clic-ffi requires the `json` feature to be enabled",
        )
    }
    #[cfg(feature = "json")]
    match run_json_inner(request_json) {
        Ok(val) => val.to_json_string(),
        Err(err) => error_to_json(&err).to_json_string(),
    }
}

/// Validates a directly instantiated value map against a JSON schema,
/// collecting all declarative constraint and cross-field relation errors.
pub fn validate_json(request_json: &str) -> String {
    #[cfg(not(feature = "json"))]
    {
        let _ = request_json;
        error_json_raw(
            "usage",
            clic::exit::USAGE,
            "clic-ffi requires the `json` feature to be enabled",
        )
    }
    #[cfg(feature = "json")]
    match validate_json_inner(request_json) {
        Ok(val) => val.to_json_string(),
        Err(err) => error_to_json(&err).to_json_string(),
    }
}

/// C-ABI entrypoint wrapping [`run_json`]. The returned NUL-terminated UTF-8
/// JSON string must be freed with [`clic_free`].
///
/// # Safety
/// `request_json` must be a valid NUL-terminated UTF-8 C string pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_run(request_json: *const c_char) -> *mut c_char {
    let response = match unsafe { read_c_str(request_json) } {
        Ok(text) => run_json(text),
        Err(msg) => error_json_raw("usage", clic::exit::USAGE, msg),
    };
    into_c_string(response)
}

/// C-ABI entrypoint wrapping [`validate_json`]. The returned NUL-terminated
/// UTF-8 JSON string must be freed with [`clic_free`].
///
/// # Safety
/// `request_json` must be a valid NUL-terminated UTF-8 C string pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_validate(request_json: *const c_char) -> *mut c_char {
    let response = match unsafe { read_c_str(request_json) } {
        Ok(text) => validate_json(text),
        Err(msg) => error_json_raw("usage", clic::exit::USAGE, msg),
    };
    into_c_string(response)
}

/// Frees a C string previously returned by [`clic_run`] or [`clic_validate`].
///
/// # Safety
/// `ptr` must be null or a pointer returned by [`clic_run`] or [`clic_validate`]
/// that has not already been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(unsafe { CString::from_raw(ptr) });
    }
}

unsafe fn read_c_str<'a>(ptr: *const c_char) -> Result<&'a str, &'static str> {
    if ptr.is_null() {
        return Err("null request pointer");
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|_| "request JSON must be valid UTF-8")
}

fn into_c_string(mut text: String) -> *mut c_char {
    if text.contains('\0') {
        text = text.replace('\0', "\\u0000");
    }
    CString::new(text)
        .expect("NUL bytes already escaped")
        .into_raw()
}

fn error_json_raw(kind: &str, exit_code: u8, message: &str) -> String {
    format!(
        "{{\"status\":\"error\",\"kind\":\"{kind}\",\"exit_code\":{exit_code},\"message\":\"{message}\",\"issues\":[{{\"kind\":\"{kind}\",\"origin\":null,\"path\":[],\"line\":null,\"message\":\"{message}\"}}]}}"
    )
}

#[cfg(feature = "json")]
fn run_json_inner(request_json: &str) -> Result<JsonVal, Error> {
    let origin = Origin::file("<ffi>", PathBuf::new(), request_json.to_owned());
    let req = JsonFormat.parse(&origin, request_json)?;

    let schema_entry = req
        .get("schema")
        .ok_or_else(|| schema::schema_err("request missing `schema` object"))?;
    let schema_table = schema::expect_object(schema_entry, "schema")?;
    let compiled = schema::compile_cached(schema_table)?;

    let args = parse_string_array(req.get("args"), "args")?;
    let env = parse_env_pairs(req.get("env"))?;

    let mut options = ParseOptions::new();
    if let Some(cwd) = schema::opt_str(&req, "cwd")? {
        options = options.with_cwd(PathBuf::from(cwd));
    }
    if let Some(sys_dir) = schema::opt_str(&req, "system_config_dir")? {
        options = options.with_system_config_dir(PathBuf::from(sys_dir));
    }
    if let Some(mock_entry) = req.get("mock_prompts")
        && !matches!(mock_entry.node, Node::Scalar(Scalar::Null))
    {
        let items = schema::expect_list(mock_entry, "mock_prompts")?;
        let mut answers = VecDeque::with_capacity(items.len());
        for item in items {
            match &item.node {
                Node::Scalar(Scalar::Null) => answers.push_back(None),
                Node::Scalar(Scalar::String(s)) => answers.push_back(Some(s.clone())),
                _ => {
                    return Err(schema::schema_err(
                        "`mock_prompts` entries must be strings or null",
                    ));
                }
            }
        }
        options = options.with_prompter(MockPrompter { answers });
    } else if schema::opt_bool(&req, "interactive_tty")?.unwrap_or(false) {
        #[cfg(feature = "interactive")]
        {
            options = options.with_prompter(clic::TerminalPrompter);
        }
    }

    let mut chosen_subcommands = Vec::new();
    let outcome = run_spec(&compiled.spec, args, env, options, |table, active, ctx| {
        chosen_subcommands = active.to_vec();
        eval::materialize_scope(&compiled.root, table, active, None, ctx)
    })?;

    match outcome {
        Outcome::Run(parsed) => Ok(JsonVal::Object(vec![
            ("status".to_owned(), JsonVal::String("run".to_owned())),
            ("values".to_owned(), parsed.value),
            (
                "subcommands".to_owned(),
                JsonVal::Array(
                    chosen_subcommands
                        .into_iter()
                        .map(JsonVal::String)
                        .collect(),
                ),
            ),
            (
                "files".to_owned(),
                JsonVal::Array(
                    parsed
                        .files
                        .into_iter()
                        .map(|p| JsonVal::String(p.to_string_lossy().into_owned()))
                        .collect(),
                ),
            ),
            (
                "warnings".to_owned(),
                JsonVal::Array(
                    parsed
                        .warnings
                        .into_iter()
                        .map(|w| JsonVal::String(w.to_string()))
                        .collect(),
                ),
            ),
        ])),
        Outcome::Exit { stdout, code } => Ok(JsonVal::Object(vec![
            ("status".to_owned(), JsonVal::String("exit".to_owned())),
            ("stdout".to_owned(), JsonVal::String(stdout)),
            ("code".to_owned(), JsonVal::Uint(u128::from(code))),
        ])),
    }
}

#[cfg(feature = "json")]
fn validate_json_inner(request_json: &str) -> Result<JsonVal, Error> {
    let origin = Origin::file("<ffi>", PathBuf::new(), request_json.to_owned());
    let req = JsonFormat.parse(&origin, request_json)?;

    let schema_entry = req
        .get("schema")
        .ok_or_else(|| schema::schema_err("request missing `schema` object"))?;
    let schema_table = schema::expect_object(schema_entry, "schema")?;
    let compiled = schema::compile_cached(schema_table)?;

    let values_entry = req
        .get("values")
        .ok_or_else(|| schema::schema_err("request missing `values` object"))?;
    let values_table = schema::expect_object(values_entry, "values")?;
    let subcommands = parse_string_array(req.get("subcommands"), "subcommands")?;

    let mut ctx = ReadCtx::new();
    eval::validate_scope(&compiled.root, values_table, &subcommands, &mut ctx);
    ctx.finish()?;

    Ok(JsonVal::Object(vec![(
        "status".to_owned(),
        JsonVal::String("ok".to_owned()),
    )]))
}

#[cfg(feature = "json")]
fn parse_string_array(
    entry: Option<&clic::tree::Entry>,
    label: &str,
) -> Result<Vec<String>, Error> {
    let Some(entry) = entry else {
        return Ok(Vec::new());
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(Vec::new());
    }
    let list = schema::expect_list(entry, label)?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        match &item.node {
            Node::Scalar(Scalar::String(s)) => out.push(s.clone()),
            _ => return Err(schema::schema_err(format!("`{label}` must hold strings"))),
        }
    }
    Ok(out)
}

#[cfg(feature = "json")]
fn parse_env_pairs(entry: Option<&clic::tree::Entry>) -> Result<Vec<(String, String)>, Error> {
    let Some(entry) = entry else {
        return Ok(Vec::new());
    };
    match &entry.node {
        Node::Scalar(Scalar::Null) => Ok(Vec::new()),
        Node::Table(map) => {
            let mut out = Vec::with_capacity(map.len());
            for (k, v) in map {
                match &v.node {
                    Node::Scalar(Scalar::String(s)) => out.push((k.clone(), s.clone())),
                    _ => return Err(schema::schema_err("`env` object values must be strings")),
                }
            }
            Ok(out)
        }
        Node::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let pair = schema::expect_list(item, "env pair")?;
                if pair.len() != 2 {
                    return Err(schema::schema_err("each `env` entry must be [key, value]"));
                }
                match (&pair[0].node, &pair[1].node) {
                    (Node::Scalar(Scalar::String(k)), Node::Scalar(Scalar::String(v))) => {
                        out.push((k.clone(), v.clone()));
                    }
                    _ => {
                        return Err(schema::schema_err(
                            "`env` pair entries must be [string, string]",
                        ));
                    }
                }
            }
            Ok(out)
        }
        _ => Err(schema::schema_err(
            "`env` must be a JSON object or array of [key, value] pairs",
        )),
    }
}

#[cfg(feature = "json")]
fn error_to_json(err: &Error) -> JsonVal {
    let issues = err
        .issues()
        .iter()
        .map(|issue| {
            JsonVal::Object(vec![
                (
                    "kind".to_owned(),
                    JsonVal::String(error_kind_name(issue.kind()).to_owned()),
                ),
                (
                    "origin".to_owned(),
                    match issue.origin() {
                        Some(o) => JsonVal::String(o.to_owned()),
                        None => JsonVal::Null,
                    },
                ),
                (
                    "path".to_owned(),
                    JsonVal::Array(
                        issue
                            .path()
                            .iter()
                            .map(|p| JsonVal::String(p.clone()))
                            .collect(),
                    ),
                ),
                (
                    "line".to_owned(),
                    match issue.line() {
                        Some(l) => JsonVal::String(l.to_owned()),
                        None => JsonVal::Null,
                    },
                ),
                (
                    "message".to_owned(),
                    JsonVal::String(issue.message().to_owned()),
                ),
            ])
        })
        .collect();
    JsonVal::Object(vec![
        ("status".to_owned(), JsonVal::String("error".to_owned())),
        (
            "kind".to_owned(),
            JsonVal::String(error_kind_name(err.kind()).to_owned()),
        ),
        (
            "exit_code".to_owned(),
            JsonVal::Uint(u128::from(err.exit_code())),
        ),
        ("message".to_owned(), JsonVal::String(err.to_string())),
        ("issues".to_owned(), JsonVal::Array(issues)),
    ])
}

#[cfg(feature = "json")]
fn error_kind_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Usage => "usage",
        ErrorKind::Io => "io",
        ErrorKind::Syntax => "syntax",
        ErrorKind::Operation => "operation",
        ErrorKind::Deserialize => "deserialize",
        ErrorKind::Validation => "validation",
        ErrorKind::Order => "order",
        ErrorKind::Cancelled => "cancelled",
    }
}

#[cfg(feature = "json")]
struct MockPrompter {
    answers: VecDeque<Option<String>>,
}

#[cfg(feature = "json")]
impl Prompter for MockPrompter {
    fn is_interactive(&self) -> bool {
        true
    }

    fn prompt_line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
        Ok(self.answers.pop_front().flatten())
    }
}
