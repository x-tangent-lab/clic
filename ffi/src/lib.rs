//! C-ABI bridge exposing `clic`'s unified CLI, environment variable,
//! multi-format configuration file, and interactive prompt engine to non-Rust
//! language bindings (Python, Mojo, and any other FFI consumer).

#[cfg(feature = "json")]
mod eval;
#[cfg(feature = "json")]
mod json_out;
#[cfg(feature = "json")]
mod schema;

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

#[cfg(feature = "json")]
use std::collections::VecDeque;
#[cfg(feature = "json")]
use std::io;
#[cfg(feature = "json")]
use std::path::PathBuf;
#[cfg(feature = "json")]
use std::rc::Rc;
#[cfg(feature = "json")]
use std::sync::Arc;

#[cfg(feature = "json")]
use clic::error::{Error, ErrorKind};
#[cfg(feature = "json")]
use clic::format::ConfigFormat;
#[cfg(feature = "json")]
use clic::format::json::JsonFormat;
#[cfg(feature = "json")]
use clic::prompt::Prompter;
#[cfg(feature = "json")]
use clic::run::run_spec_with_prompt_validator;
#[cfg(feature = "json")]
use clic::tree::{Node, Origin, Scalar, Table};
#[cfg(feature = "json")]
use clic::value::ReadCtx;
#[cfg(feature = "json")]
use clic::{Outcome, ParseOptions};

#[cfg(feature = "json")]
use crate::json_out::JsonVal;

/// Current C-ABI protocol version exported by [`clic_abi_version`].
pub const ABI_VERSION: u32 = 3;

/// Opaque compiled schema handle returned by [`clic_compile_schema`] and freed
/// by [`clic_free_schema`]. Safe to share across calls on any thread once
/// created.
pub struct ClicSchema {
    #[cfg(feature = "json")]
    compiled: Arc<schema::CompiledCommand>,
}

/// Result-writer callback passed by Rust into host-language callbacks so
/// callers (Python, Mojo, C) can return UTF-8 JSON bytes synchronously without
/// cross-allocator memory management.
pub type ClicWriteResult =
    unsafe extern "C" fn(rust_ctx: *mut c_void, ptr: *const c_char, len: usize);

/// Generic synchronous callback signature shared across custom formats,
/// custom prompters, and custom field validators.
///
/// The callback reads NUL-terminated UTF-8 JSON from `req_json` and writes its
/// UTF-8 JSON response via `write_result(rust_ctx, ptr, len)` before returning.
pub type ClicCallback = unsafe extern "C" fn(
    user_data: *mut c_void,
    req_json: *const c_char,
    write_result: ClicWriteResult,
    rust_ctx: *mut c_void,
);

/// Optional host-language callback table passed to [`clic_run_with_hooks`],
/// [`clic_run_compiled`], [`clic_validate_with_hooks`], and
/// [`clic_validate_compiled`].
///
/// Callers must initialize `struct_size` to `std::mem::size_of::<ClicHooks>()`
/// (`sizeof(ClicHooks)` in C). Any callback field may be `None` / null.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClicHooks {
    pub struct_size: usize,
    pub user_data: *mut c_void,
    pub prompt_cb: Option<ClicCallback>,
    pub format_cb: Option<ClicCallback>,
    pub validate_cb: Option<ClicCallback>,
    pub parse_cb: Option<ClicCallback>,
}

impl ClicHooks {
    /// Creates an empty hook table with `struct_size` initialized for the
    /// current ABI.
    pub const fn new() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>(),
            user_data: std::ptr::null_mut(),
            prompt_cb: None,
            format_cb: None,
            validate_cb: None,
            parse_cb: None,
        }
    }
}

impl Default for ClicHooks {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns the C-ABI protocol version ([`ABI_VERSION`]) so language bindings
/// can verify shared-library compatibility at load time.
#[unsafe(no_mangle)]
pub extern "C" fn clic_abi_version() -> u32 {
    ABI_VERSION
}

/// Compiles and validates a JSON command schema once into an opaque
/// [`ClicSchema`] handle for reuse with [`clic_run_compiled`] and
/// [`clic_validate_compiled`].
///
/// Always returns a NUL-terminated JSON string (`{"status":"ok"}` on success,
/// or a structured error object on failure) that must be freed with
/// [`clic_free`]. On success, `*out_handle` is populated with a non-null handle
/// that must later be freed with [`clic_free_schema`]. On failure,
/// `*out_handle` is set to null.
///
/// # Safety
/// `schema_json` must be a valid NUL-terminated UTF-8 C string pointer.
/// `out_handle` must be a valid writable pointer to a `*mut ClicSchema`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_compile_schema(
    schema_json: *const c_char,
    out_handle: *mut *mut ClicSchema,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if out_handle.is_null() {
            return error_json_raw("usage", clic::exit::USAGE, "null out_handle pointer");
        }
        unsafe {
            *out_handle = std::ptr::null_mut();
        }
        let text = match unsafe { read_c_str(schema_json) } {
            Ok(t) => t,
            Err(msg) => return error_json_raw("usage", clic::exit::USAGE, msg),
        };
        #[cfg(not(feature = "json"))]
        {
            let _ = text;
            error_json_raw(
                "usage",
                clic::exit::USAGE,
                "clic-ffi requires the `json` feature to be enabled",
            )
        }
        #[cfg(feature = "json")]
        match compile_schema_json(text) {
            Ok(handle) => {
                unsafe {
                    *out_handle = Box::into_raw(Box::new(handle));
                }
                "{\"status\":\"ok\"}".to_owned()
            }
            Err(err) => error_to_json(&err).to_json_string(),
        }
    }));
    match result {
        Ok(resp) => into_c_string(resp),
        Err(_) => {
            if !out_handle.is_null() {
                unsafe {
                    *out_handle = std::ptr::null_mut();
                }
            }
            into_c_string(error_json_raw(
                "operation",
                clic::exit::ERROR,
                "internal panic in clic_compile_schema",
            ))
        }
    }
}

/// Frees a [`ClicSchema`] handle returned by [`clic_compile_schema`].
///
/// # Safety
/// `handle` must be null or a pointer returned by [`clic_compile_schema`] that
/// has not already been freed and is not concurrently in use.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_free_schema(handle: *mut ClicSchema) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !handle.is_null() {
            drop(unsafe { Box::from_raw(handle) });
        }
    }));
}

/// Executes `clic`'s full parsing pipeline against a JSON request describing
/// the schema, CLI arguments, environment variables, working directory, and
/// prompting options. Always returns a valid JSON response string.
pub fn run_json(request_json: &str) -> String {
    run_json_with_hooks(request_json, None)
}

/// Like [`run_json`], enabling optional host callbacks for custom formats,
/// custom prompters, and live custom field validators.
pub fn run_json_with_hooks(request_json: &str, hooks: Option<ClicHooks>) -> String {
    #[cfg(not(feature = "json"))]
    {
        let _ = (request_json, hooks);
        error_json_raw(
            "usage",
            clic::exit::USAGE,
            "clic-ffi requires the `json` feature to be enabled",
        )
    }
    #[cfg(feature = "json")]
    match run_json_inner(request_json, hooks) {
        Ok(val) => val.to_json_string(),
        Err(err) => error_to_json(&err).to_json_string(),
    }
}

/// Validates a directly instantiated value map against a JSON schema,
/// collecting all declarative constraint, enum, and cross-field relation errors.
pub fn validate_json(request_json: &str) -> String {
    validate_json_with_hooks(request_json, None)
}

/// Like [`validate_json`], enabling optional host custom field validators.
pub fn validate_json_with_hooks(request_json: &str, hooks: Option<ClicHooks>) -> String {
    #[cfg(not(feature = "json"))]
    {
        let _ = (request_json, hooks);
        error_json_raw(
            "usage",
            clic::exit::USAGE,
            "clic-ffi requires the `json` feature to be enabled",
        )
    }
    #[cfg(feature = "json")]
    match validate_json_inner(request_json, hooks) {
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
    unsafe { clic_run_with_hooks(request_json, std::ptr::null()) }
}

/// C-ABI entrypoint wrapping [`run_json_with_hooks`]. The returned
/// NUL-terminated UTF-8 JSON string must be freed with [`clic_free`].
///
/// # Safety
/// `request_json` must be a valid NUL-terminated UTF-8 C string pointer.
/// `hooks` must be null or point to a valid [`ClicHooks`] struct initialized
/// with `struct_size == sizeof(ClicHooks)` whose callbacks remain valid for the
/// duration of this synchronous call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_run_with_hooks(
    request_json: *const c_char,
    hooks: *const ClicHooks,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let hooks_opt = match unsafe { read_hooks(hooks) } {
            Ok(h) => h,
            Err(msg) => return error_json_raw("usage", clic::exit::USAGE, &msg),
        };
        match unsafe { read_c_str(request_json) } {
            Ok(text) => run_json_with_hooks(text, hooks_opt),
            Err(msg) => error_json_raw("usage", clic::exit::USAGE, msg),
        }
    }));
    into_c_string(result.unwrap_or_else(|_| {
        error_json_raw(
            "operation",
            clic::exit::ERROR,
            "internal panic in clic_run_with_hooks",
        )
    }))
}

/// C-ABI entrypoint running `clic`'s parsing pipeline against a precompiled
/// [`ClicSchema`] handle without re-parsing or re-hashing the schema JSON.
/// The returned NUL-terminated UTF-8 JSON string must be freed with [`clic_free`].
///
/// # Safety
/// `handle` must be a valid non-null pointer returned by [`clic_compile_schema`].
/// `request_json` must be a valid NUL-terminated UTF-8 C string pointer.
/// `hooks` must be null or point to a valid [`ClicHooks`] struct initialized
/// with `struct_size == sizeof(ClicHooks)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_run_compiled(
    handle: *const ClicSchema,
    request_json: *const c_char,
    hooks: *const ClicHooks,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return error_json_raw("usage", clic::exit::USAGE, "null schema handle");
        }
        let hooks_opt = match unsafe { read_hooks(hooks) } {
            Ok(h) => h,
            Err(msg) => return error_json_raw("usage", clic::exit::USAGE, &msg),
        };
        let text = match unsafe { read_c_str(request_json) } {
            Ok(t) => t,
            Err(msg) => return error_json_raw("usage", clic::exit::USAGE, msg),
        };
        #[cfg(not(feature = "json"))]
        {
            let _ = (text, hooks_opt);
            error_json_raw(
                "usage",
                clic::exit::USAGE,
                "clic-ffi requires the `json` feature to be enabled",
            )
        }
        #[cfg(feature = "json")]
        {
            let compiled = unsafe { &(*handle).compiled };
            match run_compiled_inner(compiled, text, hooks_opt) {
                Ok(val) => val.to_json_string(),
                Err(err) => error_to_json(&err).to_json_string(),
            }
        }
    }));
    into_c_string(result.unwrap_or_else(|_| {
        error_json_raw(
            "operation",
            clic::exit::ERROR,
            "internal panic in clic_run_compiled",
        )
    }))
}

/// C-ABI entrypoint wrapping [`validate_json`]. The returned NUL-terminated
/// UTF-8 JSON string must be freed with [`clic_free`].
///
/// # Safety
/// `request_json` must be a valid NUL-terminated UTF-8 C string pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_validate(request_json: *const c_char) -> *mut c_char {
    unsafe { clic_validate_with_hooks(request_json, std::ptr::null()) }
}

/// C-ABI entrypoint wrapping [`validate_json_with_hooks`]. The returned
/// NUL-terminated UTF-8 JSON string must be freed with [`clic_free`].
///
/// # Safety
/// `request_json` must be a valid NUL-terminated UTF-8 C string pointer.
/// `hooks` must be null or point to a valid [`ClicHooks`] struct initialized
/// with `struct_size == sizeof(ClicHooks)` whose callbacks remain valid for the
/// duration of this synchronous call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_validate_with_hooks(
    request_json: *const c_char,
    hooks: *const ClicHooks,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let hooks_opt = match unsafe { read_hooks(hooks) } {
            Ok(h) => h,
            Err(msg) => return error_json_raw("usage", clic::exit::USAGE, &msg),
        };
        match unsafe { read_c_str(request_json) } {
            Ok(text) => validate_json_with_hooks(text, hooks_opt),
            Err(msg) => error_json_raw("usage", clic::exit::USAGE, msg),
        }
    }));
    into_c_string(result.unwrap_or_else(|_| {
        error_json_raw(
            "operation",
            clic::exit::ERROR,
            "internal panic in clic_validate_with_hooks",
        )
    }))
}

/// C-ABI entrypoint validating directly constructed values against a precompiled
/// [`ClicSchema`] handle. The returned NUL-terminated UTF-8 JSON string must be
/// freed with [`clic_free`].
///
/// # Safety
/// `handle` must be a valid non-null pointer returned by [`clic_compile_schema`].
/// `request_json` must be a valid NUL-terminated UTF-8 C string pointer.
/// `hooks` must be null or point to a valid [`ClicHooks`] struct initialized
/// with `struct_size == sizeof(ClicHooks)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_validate_compiled(
    handle: *const ClicSchema,
    request_json: *const c_char,
    hooks: *const ClicHooks,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return error_json_raw("usage", clic::exit::USAGE, "null schema handle");
        }
        let hooks_opt = match unsafe { read_hooks(hooks) } {
            Ok(h) => h,
            Err(msg) => return error_json_raw("usage", clic::exit::USAGE, &msg),
        };
        let text = match unsafe { read_c_str(request_json) } {
            Ok(t) => t,
            Err(msg) => return error_json_raw("usage", clic::exit::USAGE, msg),
        };
        #[cfg(not(feature = "json"))]
        {
            let _ = (text, hooks_opt);
            error_json_raw(
                "usage",
                clic::exit::USAGE,
                "clic-ffi requires the `json` feature to be enabled",
            )
        }
        #[cfg(feature = "json")]
        {
            let compiled = unsafe { &(*handle).compiled };
            match validate_compiled_inner(compiled, text, hooks_opt) {
                Ok(val) => val.to_json_string(),
                Err(err) => error_to_json(&err).to_json_string(),
            }
        }
    }));
    into_c_string(result.unwrap_or_else(|_| {
        error_json_raw(
            "operation",
            clic::exit::ERROR,
            "internal panic in clic_validate_compiled",
        )
    }))
}

/// Frees a C string previously returned by `clic_*` entrypoints.
///
/// # Safety
/// `ptr` must be null or a pointer returned by one of the `clic_*` functions
/// that has not already been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clic_free(ptr: *mut c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !ptr.is_null() {
            drop(unsafe { CString::from_raw(ptr) });
        }
    }));
}

unsafe fn read_hooks(hooks: *const ClicHooks) -> Result<Option<ClicHooks>, String> {
    if hooks.is_null() {
        return Ok(None);
    }
    let expected = std::mem::size_of::<ClicHooks>();
    // SAFETY: Caller passes a pointer to a `ClicHooks` whose first field is `struct_size`.
    let got = unsafe { *(hooks as *const usize) };
    if got != expected {
        return Err(format!(
            "invalid ClicHooks.struct_size {got} (expected {expected})"
        ));
    }
    // SAFETY: `got == expected` confirms the full `ClicHooks` struct is valid to read.
    Ok(Some(unsafe { *hooks }))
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
unsafe extern "C" fn write_result_buf(rust_ctx: *mut c_void, ptr: *const c_char, len: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if rust_ctx.is_null() || ptr.is_null() || len == 0 {
            return;
        }
        let out = unsafe { &mut *(rust_ctx as *mut String) };
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        out.clear();
        out.push_str(&String::from_utf8_lossy(bytes));
    }));
}

#[cfg(feature = "json")]
fn invoke_callback(cb: ClicCallback, user_data: *mut c_void, req: &JsonVal) -> String {
    let mut text = req.to_json_string();
    if text.contains('\0') {
        text = text.replace('\0', "\\u0000");
    }
    let c_req = CString::new(text).expect("NUL bytes already escaped");
    let mut out = String::new();
    unsafe {
        cb(
            user_data,
            c_req.as_ptr(),
            write_result_buf,
            (&mut out as *mut String).cast::<c_void>(),
        );
    }
    out
}

#[cfg(feature = "json")]
fn call_host_validator(hooks: Option<ClicHooks>, id: &str, val: &JsonVal) -> Result<(), String> {
    let Some(h) = hooks else {
        return Err(format!(
            "field validator `{id}` cannot run because no `ClicHooks` were provided"
        ));
    };
    let Some(cb) = h.validate_cb else {
        return Err(format!(
            "field validator `{id}` cannot run because `ClicHooks.validate_cb` is null"
        ));
    };
    let req = JsonVal::Object(vec![
        ("id".to_owned(), JsonVal::String(id.to_owned())),
        ("value".to_owned(), val.clone()),
    ]);
    let raw = invoke_callback(cb, h.user_data, &req);
    if raw.is_empty() {
        return Err("validator callback returned no response".to_owned());
    }
    let origin = Origin::file("", PathBuf::new(), String::new());
    let table = JsonFormat
        .parse(&origin, &raw)
        .map_err(|e| format!("invalid validator callback response: {e}"))?;
    if let Some(err) = schema::opt_str(&table, "err").map_err(|e| e.to_string())? {
        return Err(err.to_owned());
    }
    Ok(())
}

#[cfg(feature = "json")]
fn call_host_parser(
    hooks: Option<ClicHooks>,
    id: &str,
    raw_value: &str,
) -> Result<JsonVal, eval::ParseHookError> {
    let Some(h) = hooks else {
        return Err(eval::ParseHookError::HookUnavailable(format!(
            "custom leaf parser `{id}` cannot run because no `ClicHooks` were provided"
        )));
    };
    let Some(cb) = h.parse_cb else {
        return Err(eval::ParseHookError::HookUnavailable(format!(
            "custom leaf parser `{id}` cannot run because `ClicHooks.parse_cb` is null"
        )));
    };
    let req = JsonVal::Object(vec![
        ("id".to_owned(), JsonVal::String(id.to_owned())),
        ("value".to_owned(), JsonVal::String(raw_value.to_owned())),
    ]);
    let raw = invoke_callback(cb, h.user_data, &req);
    if raw.is_empty() {
        return Err(eval::ParseHookError::HookUnavailable(
            "parser callback returned no response".to_owned(),
        ));
    }
    let origin = Origin::file("", PathBuf::new(), String::new());
    let table = JsonFormat.parse(&origin, &raw).map_err(|e| {
        eval::ParseHookError::HookUnavailable(format!("invalid parser callback response: {e}"))
    })?;
    if let Some(err) = schema::opt_str(&table, "err")
        .map_err(|e| eval::ParseHookError::HookUnavailable(e.to_string()))?
    {
        return Err(eval::ParseHookError::InvalidValue(err.to_owned()));
    }
    let ok_entry = table.get("ok").ok_or_else(|| {
        eval::ParseHookError::HookUnavailable(
            "parser callback response missing `ok` or `err`".to_owned(),
        )
    })?;
    Ok(schema::node_to_json(&ok_entry.node))
}

#[cfg(feature = "json")]
fn compile_schema_json(schema_json: &str) -> Result<ClicSchema, Error> {
    let origin = Origin::file("", PathBuf::new(), String::new());
    let table = JsonFormat.parse(&origin, schema_json)?;
    let compiled = schema::compile_validated(&table)?;
    Ok(ClicSchema {
        compiled: Arc::new(compiled),
    })
}

#[cfg(feature = "json")]
fn run_json_inner(request_json: &str, hooks: Option<ClicHooks>) -> Result<JsonVal, Error> {
    let origin = Origin::file("", PathBuf::new(), String::new());
    let req = JsonFormat.parse(&origin, request_json)?;

    let schema_entry = req
        .get("schema")
        .ok_or_else(|| schema::schema_err("request missing `schema` object"))?;
    let schema_table = schema::expect_object(schema_entry, "schema")?;
    let compiled = schema::compile_cached(schema_table)?;
    run_with_compiled(&compiled, &req, hooks)
}

#[cfg(feature = "json")]
fn run_compiled_inner(
    compiled: &schema::CompiledCommand,
    request_json: &str,
    hooks: Option<ClicHooks>,
) -> Result<JsonVal, Error> {
    let origin = Origin::file("", PathBuf::new(), String::new());
    let req = JsonFormat.parse(&origin, request_json)?;
    run_with_compiled(compiled, &req, hooks)
}

#[cfg(feature = "json")]
fn run_with_compiled(
    compiled: &schema::CompiledCommand,
    req: &Table,
    hooks: Option<ClicHooks>,
) -> Result<JsonVal, Error> {
    let args = parse_string_array(req.get("args"), "args")?;
    let env: Vec<(std::ffi::OsString, std::ffi::OsString)> =
        if schema::opt_bool(req, "use_process_env")?.unwrap_or(false) {
            std::env::vars_os().collect()
        } else {
            parse_env_pairs(req.get("env"))?
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect()
        };

    let mut options = ParseOptions::new();
    if let Some(cwd) = schema::opt_str(req, "cwd")? {
        options = options.with_cwd(PathBuf::from(cwd));
    }
    if let Some(sys_dir) = schema::opt_str(req, "system_config_dir")? {
        options = options.with_system_config_dir(PathBuf::from(sys_dir));
    }
    if let Some(def_fmt) = schema::opt_str(req, "default_format")? {
        options = options.with_default_format(def_fmt);
    }
    if let Some(stdin_text) = schema::opt_str(req, "stdin")? {
        options = options.with_stdin(stdin_text);
    }
    if let Some(layers_entry) = req.get("config_layers")
        && !matches!(layers_entry.node, Node::Scalar(Scalar::Null))
    {
        for item in schema::expect_list(layers_entry, "config_layers")? {
            let obj = schema::expect_object(item, "config_layer")?;
            let kind = schema::opt_str(obj, "kind")?
                .ok_or_else(|| schema::schema_err("config_layer missing `kind`"))?;
            let mut layer = match kind {
                "str" => {
                    let fmt = schema::opt_str(obj, "format")?
                        .ok_or_else(|| schema::schema_err("`str` config_layer missing `format`"))?;
                    let text = schema::opt_str(obj, "text")?
                        .ok_or_else(|| schema::schema_err("`str` config_layer missing `text`"))?;
                    let mut l = clic::ConfigLayer::str(fmt, text);
                    if let Some(name) = schema::opt_str(obj, "name")? {
                        l = l.with_name(name);
                    }
                    if let Some(base_dir) = schema::opt_str(obj, "base_dir")? {
                        l = l.with_base_dir(PathBuf::from(base_dir));
                    }
                    l
                }
                "file" | "optional_file" => {
                    let path = schema::opt_str(obj, "path")?
                        .ok_or_else(|| schema::schema_err("file config_layer missing `path`"))?;
                    let mut l = if kind == "optional_file" {
                        clic::ConfigLayer::optional_file(PathBuf::from(path))
                    } else {
                        clic::ConfigLayer::file(PathBuf::from(path))
                    };
                    if let Some(fmt) = schema::opt_str(obj, "format")? {
                        l = l.with_format(fmt);
                    }
                    l
                }
                other => {
                    return Err(schema::schema_err(format!(
                        "unknown config_layer kind `{other}` (expected `str`, `file`, or `optional_file`)"
                    )));
                }
            };
            if schema::opt_bool(obj, "before_discovered")?.unwrap_or(false) {
                layer = layer.before_discovered();
            }
            options = options.with_config_layer(layer);
        }
    }

    if let Some(fmts_entry) = req.get("custom_formats")
        && !matches!(fmts_entry.node, Node::Scalar(Scalar::Null))
    {
        let Some(format_cb) = hooks.and_then(|h| h.format_cb) else {
            return Err(schema::schema_err(
                "`custom_formats` requires `ClicHooks.format_cb`",
            ));
        };
        let user_data = hooks.map_or(std::ptr::null_mut(), |h| h.user_data);
        for item in schema::expect_list(fmts_entry, "custom_formats")? {
            let obj = schema::expect_object(item, "custom_format")?;
            let id = schema::opt_str(obj, "id")?
                .ok_or_else(|| schema::schema_err("custom_format missing `id`"))?
                .to_owned();
            let exts = parse_string_array(obj.get("extensions"), "extensions")?;
            if exts.is_empty() {
                return Err(schema::schema_err(
                    "custom_format requires at least one extension",
                ));
            }
            let can_serialize = schema::opt_bool(obj, "can_serialize")?.unwrap_or(false);
            let mut ext_arena = schema::SchemaArena::new();
            let ext_refs: Vec<&'static str> = exts.iter().map(|s| ext_arena.alloc_str(s)).collect();
            let extensions = ext_arena.alloc_slice(ext_refs);
            options = options.with_format(FfiFormat {
                id,
                extensions,
                can_serialize,
                cb: format_cb,
                user_data,
                _arena: ext_arena,
            });
        }
    }

    if schema::opt_bool(req, "custom_prompter")?.unwrap_or(false) {
        let Some(prompt_cb) = hooks.and_then(|h| h.prompt_cb) else {
            return Err(schema::schema_err(
                "`custom_prompter` requires `ClicHooks.prompt_cb`",
            ));
        };
        let user_data = hooks.map_or(std::ptr::null_mut(), |h| h.user_data);
        options = options.with_prompter(FfiPrompter {
            cb: prompt_cb,
            user_data,
        });
    } else if let Some(mock_entry) = req.get("mock_prompts")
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
    } else if schema::opt_bool(req, "interactive_tty")?.unwrap_or(false) {
        #[cfg(feature = "interactive")]
        {
            options = options.with_prompter(clic::TerminalPrompter::new());
        }
    }

    let mut chosen_subcommands = Vec::new();
    let outcome = run_spec_with_prompt_validator(
        &compiled.spec,
        args,
        env,
        options,
        |path, entry| {
            eval::validate_prompted_field(
                &compiled.root,
                compiled.spec.redacted,
                path,
                entry,
                &mut |id, val| call_host_validator(hooks, id, val),
                &mut |id, raw| call_host_parser(hooks, id, raw),
            )
        },
        |table, active, ctx| {
            chosen_subcommands = active.to_vec();
            eval::materialize_scope(
                &compiled.root,
                table,
                active,
                None,
                ctx,
                &mut |id, val| call_host_validator(hooks, id, val),
                &mut |id, raw| call_host_parser(hooks, id, raw),
            )
        },
    )?;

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
                JsonVal::Array(parsed.warnings.iter().map(warning_to_json).collect()),
            ),
        ])),
        Outcome::Exit { stdout, code, .. } => Ok(JsonVal::Object(vec![
            ("status".to_owned(), JsonVal::String("exit".to_owned())),
            ("stdout".to_owned(), JsonVal::String(stdout)),
            ("code".to_owned(), JsonVal::Uint(u128::from(code))),
        ])),
        _ => Err(Error::new(
            ErrorKind::Operation,
            "unsupported parse outcome variant",
        )),
    }
}

#[cfg(feature = "json")]
fn validate_json_inner(request_json: &str, hooks: Option<ClicHooks>) -> Result<JsonVal, Error> {
    let origin = Origin::file("", PathBuf::new(), String::new());
    let req = JsonFormat.parse(&origin, request_json)?;

    let schema_entry = req
        .get("schema")
        .ok_or_else(|| schema::schema_err("request missing `schema` object"))?;
    let schema_table = schema::expect_object(schema_entry, "schema")?;
    let compiled = schema::compile_cached(schema_table)?;
    validate_with_compiled(&compiled, &req, hooks)
}

#[cfg(feature = "json")]
fn validate_compiled_inner(
    compiled: &schema::CompiledCommand,
    request_json: &str,
    hooks: Option<ClicHooks>,
) -> Result<JsonVal, Error> {
    let origin = Origin::file("", PathBuf::new(), String::new());
    let req = JsonFormat.parse(&origin, request_json)?;
    validate_with_compiled(compiled, &req, hooks)
}

#[cfg(feature = "json")]
fn validate_with_compiled(
    compiled: &schema::CompiledCommand,
    req: &Table,
    hooks: Option<ClicHooks>,
) -> Result<JsonVal, Error> {
    let values_entry = req
        .get("values")
        .ok_or_else(|| schema::schema_err("request missing `values` object"))?;
    let values_table = schema::expect_object(values_entry, "values")?;
    let subcommands = parse_string_array(req.get("subcommands"), "subcommands")?;

    let mut ctx = ReadCtx::new().with_redacted_marker(compiled.spec.redacted);
    eval::validate_scope(
        &compiled.root,
        values_table,
        &subcommands,
        &mut ctx,
        &mut |id, val| call_host_validator(hooks, id, val),
    );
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
fn warning_to_json(warning: &clic::Warning) -> JsonVal {
    JsonVal::Object(vec![
        (
            "kind".to_owned(),
            JsonVal::String(warning.kind().as_str().to_owned()),
        ),
        (
            "origin".to_owned(),
            match warning.origin() {
                Some(o) => JsonVal::String(o.to_owned()),
                None => JsonVal::Null,
            },
        ),
        (
            "path".to_owned(),
            JsonVal::Array(
                warning
                    .path()
                    .iter()
                    .map(|p| JsonVal::String(p.clone()))
                    .collect(),
            ),
        ),
        (
            "line".to_owned(),
            match warning.line() {
                Some(l) => JsonVal::String(l.to_owned()),
                None => JsonVal::Null,
            },
        ),
        (
            "message".to_owned(),
            JsonVal::String(warning.message().to_owned()),
        ),
        ("formatted".to_owned(), JsonVal::String(warning.to_string())),
    ])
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
    let mut fields = vec![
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
    ];
    if let Some(help) = err.help() {
        fields.push(("help".to_owned(), JsonVal::String(help.to_owned())));
    }
    JsonVal::Object(fields)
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
        _ => "error",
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

    fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.prompt_line(prompt)
    }
}

#[cfg(feature = "json")]
struct FfiPrompter {
    cb: ClicCallback,
    user_data: *mut c_void,
}

#[cfg(feature = "json")]
impl FfiPrompter {
    fn call_line(
        &mut self,
        op: &str,
        prompt: &str,
        request: Option<&clic::PromptRequest<'_>>,
    ) -> io::Result<Option<String>> {
        let mut fields = vec![
            ("op".to_owned(), JsonVal::String(op.to_owned())),
            ("prompt".to_owned(), JsonVal::String(prompt.to_owned())),
        ];
        if let Some(req) = request {
            fields.push((
                "request".to_owned(),
                JsonVal::Object(vec![
                    (
                        "prompt".to_owned(),
                        JsonVal::String(req.prompt().to_owned()),
                    ),
                    (
                        "path".to_owned(),
                        JsonVal::Array(
                            req.path()
                                .iter()
                                .map(|s| JsonVal::String(s.clone()))
                                .collect(),
                        ),
                    ),
                    ("label".to_owned(), JsonVal::String(req.label().to_owned())),
                    (
                        "kind".to_owned(),
                        JsonVal::String(req.kind().as_str().to_owned()),
                    ),
                    (
                        "choices".to_owned(),
                        JsonVal::Array(
                            req.choices()
                                .iter()
                                .map(|s| JsonVal::String((*s).to_owned()))
                                .collect(),
                        ),
                    ),
                    (
                        "default".to_owned(),
                        match req.default() {
                            Some(d) => JsonVal::String(d.to_owned()),
                            None => JsonVal::Null,
                        },
                    ),
                    ("required".to_owned(), JsonVal::Bool(req.is_required())),
                    ("secret".to_owned(), JsonVal::Bool(req.is_secret())),
                ]),
            ));
        }
        let req = JsonVal::Object(fields);
        let raw = invoke_callback(self.cb, self.user_data, &req);
        if raw.is_empty() {
            return Ok(None);
        }
        let origin = Origin::file("", PathBuf::new(), String::new());
        let table = JsonFormat
            .parse(&origin, &raw)
            .map_err(|e| io::Error::other(e.to_string()))?;
        if let Some(err) =
            schema::opt_str(&table, "err").map_err(|e| io::Error::other(e.to_string()))?
        {
            return Err(io::Error::other(err.to_owned()));
        }
        match table.get("ok").map(|e| &e.node) {
            Some(Node::Scalar(Scalar::String(s))) => Ok(Some(s.clone())),
            Some(Node::Scalar(Scalar::Null)) | None => Ok(None),
            Some(other) => Err(io::Error::other(format!(
                "prompter callback returned unexpected type {}",
                other.type_name()
            ))),
        }
    }
}

#[cfg(feature = "json")]
impl Prompter for FfiPrompter {
    fn is_interactive(&self) -> bool {
        let req = JsonVal::Object(vec![(
            "op".to_owned(),
            JsonVal::String("is_interactive".to_owned()),
        )]);
        let raw = invoke_callback(self.cb, self.user_data, &req);
        let origin = Origin::file("", PathBuf::new(), String::new());
        let Ok(table) = JsonFormat.parse(&origin, &raw) else {
            return false;
        };
        schema::opt_bool(&table, "ok")
            .ok()
            .flatten()
            .unwrap_or(false)
    }

    fn prompt(&mut self, request: &clic::PromptRequest<'_>) -> io::Result<Option<String>> {
        let op = if request.is_secret() {
            "prompt_secret"
        } else {
            "prompt_line"
        };
        self.call_line(op, request.prompt(), Some(request))
    }

    fn prompt_line(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.call_line("prompt_line", prompt, None)
    }

    fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.call_line("prompt_secret", prompt, None)
    }

    fn report_error(&mut self, message: &str) {
        let req = JsonVal::Object(vec![
            ("op".to_owned(), JsonVal::String("report_error".to_owned())),
            ("message".to_owned(), JsonVal::String(message.to_owned())),
        ]);
        let _ = invoke_callback(self.cb, self.user_data, &req);
    }
}

#[cfg(feature = "json")]
struct FfiFormat {
    id: String,
    extensions: &'static [&'static str],
    can_serialize: bool,
    cb: ClicCallback,
    user_data: *mut c_void,
    // Must stay last so `extensions` is never accessed after `_arena` drops.
    _arena: schema::SchemaArena,
}

// SAFETY: `FfiFormat` lives exclusively inside the synchronous `run_json_inner`
// call on the caller's thread and is dropped before `clic_run_with_hooks` returns.
#[cfg(feature = "json")]
unsafe impl Send for FfiFormat {}
#[cfg(feature = "json")]
unsafe impl Sync for FfiFormat {}

#[cfg(feature = "json")]
impl ConfigFormat for FfiFormat {
    fn extensions(&self) -> &[&str] {
        self.extensions
    }

    fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
        let req = JsonVal::Object(vec![
            ("id".to_owned(), JsonVal::String(self.id.clone())),
            ("op".to_owned(), JsonVal::String("parse".to_owned())),
            ("name".to_owned(), JsonVal::String(origin.name().to_owned())),
            ("text".to_owned(), JsonVal::String(text.to_owned())),
        ]);
        let raw = invoke_callback(self.cb, self.user_data, &req);
        let file_origin = Origin::file(
            origin.name().to_owned(),
            origin
                .folder()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default(),
            String::new(),
        );
        let resp = JsonFormat.parse(&file_origin, &raw).map_err(|e| {
            Error::new(
                ErrorKind::Syntax,
                format!("custom format `{}` returned invalid JSON: {e}", self.id),
            )
        })?;
        if let Some(err) = schema::opt_str(&resp, "err")? {
            return Err(Error::from_issue(
                clic::Issue::new(ErrorKind::Syntax, err).with_origin(origin.name().to_owned()),
            ));
        }
        let ok_entry = resp.get("ok").ok_or_else(|| {
            Error::new(
                ErrorKind::Syntax,
                format!("custom format `{}` response missing `ok` or `err`", self.id),
            )
        })?;
        match &ok_entry.node {
            Node::Table(table) => Ok(table.clone()),
            other => Err(Error::from_issue(
                clic::Issue::new(
                    ErrorKind::Syntax,
                    format!(
                        "custom format `{}` must return a JSON object, got {}",
                        self.id,
                        other.type_name()
                    ),
                )
                .with_origin(origin.name().to_owned()),
            )),
        }
    }

    fn serialize(&self, table: &Table) -> Option<Result<String, Error>> {
        if !self.can_serialize {
            return None;
        }
        let req = JsonVal::Object(vec![
            ("id".to_owned(), JsonVal::String(self.id.clone())),
            ("op".to_owned(), JsonVal::String("serialize".to_owned())),
            (
                "table".to_owned(),
                schema::node_to_json(&Node::Table(table.clone())),
            ),
        ]);
        let raw = invoke_callback(self.cb, self.user_data, &req);
        let origin = Origin::file("", PathBuf::new(), String::new());
        let resp = match JsonFormat.parse(&origin, &raw) {
            Ok(t) => t,
            Err(e) => {
                return Some(Err(Error::new(
                    ErrorKind::Operation,
                    format!(
                        "custom format `{}` serialize returned invalid JSON: {e}",
                        self.id
                    ),
                )));
            }
        };
        match schema::opt_str(&resp, "err") {
            Ok(Some(err)) => return Some(Err(Error::new(ErrorKind::Operation, err))),
            Err(e) => return Some(Err(e)),
            Ok(None) => {}
        }
        match resp.get("ok").map(|e| &e.node) {
            Some(Node::Scalar(Scalar::String(s))) => Some(Ok(s.clone())),
            Some(other) => Some(Err(Error::new(
                ErrorKind::Operation,
                format!(
                    "custom format `{}` serialize must return a string, got {}",
                    self.id,
                    other.type_name()
                ),
            ))),
            None => Some(Err(Error::new(
                ErrorKind::Operation,
                format!(
                    "custom format `{}` serialize response missing `ok` or `err`",
                    self.id
                ),
            ))),
        }
    }
}
