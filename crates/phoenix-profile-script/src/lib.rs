use phoenix_logging::{Type, logging};
use rquickjs::{
    Coerced, Context, Ctx, Error as JsError, Function, Object, Runtime, String as JsString, Type as JsType, Value,
    context::EvalOptions, function::Rest,
};
use serde_json::Value as JsonValue;
use serde_yaml_ng::{Mapping, Value as YamlValue};
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tristr::alias::String;

const MAX_OUTPUTS: usize = 1000;
const MAX_OUTPUT_SIZE: usize = 1024 * 1024; // 1MB
const MAX_PROFILE_NAME_BYTES: usize = 1024;
const MAX_JSON_SIZE: usize = 10 * 1024 * 1024; // 10MB
const MAX_RESULT_DEPTH: usize = 512;
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(5);
const TIMED_OUT: &str = "script execution timed out after 5s";
/// Lets a script stopped at its deadline still report its console output.
const TIMEOUT_GRACE: Duration = Duration::from_secs(1);
/// QuickJS polls the interrupt handler once per 10,000 loop jumps and calls, so this allows about 100 million.
const MAX_INTERRUPT_POLLS: u32 = 10_000;
const MAX_HEAP_SIZE: usize = 512 * 1024 * 1024; // 512MB
/// Must stay well below the 2 MiB stack of the blocking threads that run scripts.
const MAX_STACK_SIZE: usize = 512 * 1024;

/// Script logs are retained when evaluation or result conversion fails.
pub type ScriptLogs = Vec<(String, String)>;

type EvalOutcome = (Result<Mapping, std::string::String>, ScriptLogs);

#[derive(Debug, PartialEq, Eq)]
pub enum MainDeclaration {
    Present,
    Missing,
}

/// A context whose scripts stop at the deadline or the operation limit. Scripts cannot catch the interruption.
struct Engine {
    context: Context,
    stopped: Rc<Cell<Option<&'static str>>>,
}

impl Engine {
    fn new(deadline: Instant) -> rquickjs::Result<Self> {
        let runtime = Runtime::new()?;
        runtime.set_memory_limit(MAX_HEAP_SIZE);
        runtime.set_max_stack_size(MAX_STACK_SIZE);

        let stopped = Rc::new(Cell::new(None));
        let reason = Rc::clone(&stopped);
        let mut polls = 0;
        runtime.set_interrupt_handler(Some(Box::new(move || {
            polls += 1;
            if reason.get().is_none() {
                if Instant::now() >= deadline {
                    reason.set(Some(TIMED_OUT));
                } else if polls > MAX_INTERRUPT_POLLS {
                    reason.set(Some("script exceeded the operation limit"));
                }
            }
            reason.get().is_some()
        })));

        Ok(Self {
            context: Context::full(&runtime)?,
            stopped,
        })
    }

    /// Clears the pending exception and describes why evaluation failed.
    fn describe(&self, ctx: &Ctx<'_>, error: &JsError) -> std::string::String {
        let thrown = error.is_exception().then(|| ctx.catch());
        if let Some(reason) = self.stopped.get() {
            return reason.to_owned();
        }
        let Some(thrown) = thrown else {
            return error.to_string();
        };
        let location = thrown
            .as_object()
            .and_then(|error| error.get::<_, Coerced<std::string::String>>("stack").ok())
            .and_then(|stack| stack.0.lines().next().map(|line| line.trim().to_owned()))
            .filter(|line| line.starts_with("at "));
        let message = thrown
            .get::<Coerced<JsString<'_>>>()
            .and_then(|text| js_text(text.0))
            .unwrap_or_else(|_| {
                ctx.catch();
                "unknown script error".to_owned()
            });
        location.map_or_else(|| message.clone(), |location| format!("{message} ({location})"))
    }
}

/// Profile scripts are sloppy-mode code unless they opt in to strict mode.
fn eval<'js>(ctx: &Ctx<'js>, source: &str) -> rquickjs::Result<Value<'js>> {
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some("script".to_owned());
    ctx.eval_with_options(source, options)
}

/// Evaluates the source and checks that the entry point is callable.
pub fn validate(source: &str) -> Result<MainDeclaration, std::string::String> {
    let engine = Engine::new(Instant::now() + SCRIPT_TIMEOUT).map_err(|err| err.to_string())?;
    engine.context.with(|ctx| {
        let evaluate = || {
            eval(
                &ctx,
                "var console = Object.freeze({log(...data){},info(...data){},error(...data){},debug(...data){},warn(...data){},table(...data){}});",
            )?;
            eval(&ctx, source)?;
            eval(&ctx, "typeof main === 'function'")
        };
        let has_main = evaluate().map_err(|err| engine.describe(&ctx, &err))?;
        Ok(if has_main.as_bool() == Some(true) {
            MainDeclaration::Present
        } else {
            MainDeclaration::Missing
        })
    })
}

/// Runs one script on the blocking pool. The engine stops the script itself; the outer timeout only
/// bounds the wait when a single native call outlasts the deadline.
pub async fn execute(script: String, config: serde_json::Value, name: String) -> EvalOutcome {
    if json_approx_size(&config) > MAX_JSON_SIZE {
        return (
            Err("Configuration size exceeds maximum allowed size".to_owned()),
            vec![],
        );
    }
    let deadline = Instant::now() + SCRIPT_TIMEOUT;
    let evaluated = tokio::task::spawn_blocking(move || eval_script(&script, &config, &name, deadline));
    match tokio::time::timeout(SCRIPT_TIMEOUT + TIMEOUT_GRACE, evaluated).await {
        Ok(Ok(evaluated)) => evaluated,
        Ok(Err(join_err)) => (Err(format!("script task panicked: {join_err}")), vec![]),
        Err(_) => (Err(TIMED_OUT.to_owned()), vec![]),
    }
}

/// Console logs survive every failure path.
fn eval_script(script: &str, config: &JsonValue, name: &str, deadline: Instant) -> EvalOutcome {
    let logs = Rc::new(RefCell::new(Vec::new()));
    let result = match Engine::new(deadline) {
        Ok(engine) => engine
            .context
            .with(|ctx| run_main(&engine, &ctx, script, config, name, &logs)),
        Err(err) => Err(format!("failed to start the script engine: {err}")),
    };
    (result, logs.take())
}

fn run_main<'js>(
    engine: &Engine,
    ctx: &Ctx<'js>,
    script: &str,
    config: &JsonValue,
    name: &str,
    logs: &Rc<RefCell<ScriptLogs>>,
) -> Result<Mapping, std::string::String> {
    bind_globals(ctx, config, logs)
        .map_err(|err| format!("failed to bind config for script: {}", engine.describe(ctx, &err)))?;
    let escaped_profile_name = escape_profile_name(name).ok_or("Name parameter too long")?;

    let failed = |reason: &str| {
        logging!(
            error,
            Type::Config,
            "Script execution error: {reason}. Script name: {name}"
        );
        engine.stopped.get().unwrap_or("Script execution failed").to_owned()
    };

    // The block keeps script declarations from clashing with globals such as `console`.
    let code = format!("{{{script};\nmain(globalThis.__verge_config__,'{escaped_profile_name}')\n}}");
    let result = eval(ctx, &code).map_err(|err| failed(&engine.describe(ctx, &err)))?;
    if !result.is_object() || result.is_function() {
        return Err("main function should return object".to_owned());
    }
    match ResultReader::default().read(&result) {
        Ok(Some(YamlValue::Mapping(mapping))) => Ok(mapping),
        Ok(_) => Err(failed("result is not a mapping")),
        Err(ReadError::TooLarge) => Err("Script result exceeds maximum allowed size".to_owned()),
        Err(ReadError::Unsupported(reason)) => Err(failed(reason)),
        Err(ReadError::Js(err)) => Err(failed(&engine.describe(ctx, &err))),
    }
}

fn bind_globals<'js>(ctx: &Ctx<'js>, config: &JsonValue, logs: &Rc<RefCell<ScriptLogs>>) -> rquickjs::Result<()> {
    let logs = Rc::clone(logs);
    let logged_bytes = Cell::new(0);
    let log = move |ctx: Ctx<'js>, args: Rest<Value<'js>>| -> rquickjs::Result<()> {
        let text = |index: usize, missing: &str| match args.get(index) {
            Some(value) => js_text(value.get::<Coerced<JsString<'js>>>()?.0),
            None => Err(throw_text(&ctx, missing)),
        };
        let level = text(0, "Missing level argument")?;
        let data = text(1, "Missing data argument")?;

        if logs.borrow().len() >= MAX_OUTPUTS {
            return Err(throw_text(&ctx, "Maximum number of log outputs exceeded"));
        }
        let new_size = logged_bytes.get() + level.len() + data.len();
        if new_size > MAX_OUTPUT_SIZE {
            return Err(throw_text(&ctx, "Maximum output size exceeded"));
        }
        logged_bytes.set(new_size);
        logs.borrow_mut().push((level.into(), data.into()));
        Ok(())
    };
    let globals = ctx.globals();
    globals.set("__verge_log__", Function::new(ctx.clone(), log)?)?;
    eval(
        ctx,
        r#"var console = Object.freeze({
        log(data){__verge_log__("log",JSON.stringify(data, null, 2))},
        info(data){__verge_log__("info",JSON.stringify(data, null, 2))},
        error(data){__verge_log__("error",JSON.stringify(data, null, 2))},
        debug(data){__verge_log__("debug",JSON.stringify(data, null, 2))},
        warn(data){__verge_log__("warn",JSON.stringify(data, null, 2))},
        table(data){__verge_log__("table",JSON.stringify(data, null, 2))},
      });"#,
    )?;
    globals.set("__verge_config__", ctx.json_parse(config.to_string())?)
}

/// Throws a plain string, which scripts can catch.
fn throw_text(ctx: &Ctx<'_>, message: &str) -> JsError {
    match JsString::from_str(ctx.clone(), message) {
        Ok(message) => ctx.throw(message.into_value()),
        Err(err) => err,
    }
}

/// JavaScript strings may hold lone surrogates, for example half of a sliced emoji. Keep them as `\uXXXX` text.
fn js_text(text: JsString<'_>) -> rquickjs::Result<std::string::String> {
    let text = text.to_cstring()?;
    let mut rest = text.as_bytes();
    let mut output = std::string::String::with_capacity(rest.len());
    loop {
        let valid = match std::str::from_utf8(rest) {
            Ok(valid) => {
                output.push_str(valid);
                return Ok(output);
            }
            Err(err) => err.valid_up_to(),
        };
        output.push_str(&std::string::String::from_utf8_lossy(&rest[..valid]));
        rest = if let [0xED, high, low, tail @ ..] = &rest[valid..] {
            let unit = 0xD000 | (u32::from(high & 0x3F) << 6) | u32::from(low & 0x3F);
            let _ = write!(output, "\\u{unit:04X}");
            tail
        } else {
            output.push(char::REPLACEMENT_CHARACTER);
            &rest[valid + 1..]
        };
    }
}

enum ReadError {
    Js(JsError),
    TooLarge,
    Unsupported(&'static str),
}

impl From<JsError> for ReadError {
    fn from(err: JsError) -> Self {
        Self::Js(err)
    }
}

/// Converts a script result while charging its estimated JSON size, so shared references cannot expand unbounded.
#[derive(Default)]
struct ResultReader<'js> {
    size: usize,
    ancestors: Vec<Value<'js>>,
}

impl<'js> ResultReader<'js> {
    /// Returns `None` for values JSON omits: `undefined` and functions.
    fn read(&mut self, value: &Value<'js>) -> Result<Option<YamlValue>, ReadError> {
        let scalar = match value.type_of() {
            JsType::Undefined | JsType::Uninitialized | JsType::Function | JsType::Constructor => return Ok(None),
            JsType::Symbol => return Err(ReadError::Unsupported("cannot convert a symbol")),
            JsType::BigInt => return Err(ReadError::Unsupported("cannot convert a bigint")),
            JsType::Null => JsonValue::Null,
            JsType::Bool => value.as_bool().into(),
            JsType::Int => value.as_int().into(),
            JsType::Float => value.as_float().into(),
            JsType::String => {
                let text = value.get::<JsString<'js>>()?;
                let text = js_text(text)?;
                self.charge(text.len() + 2)?;
                return Ok(Some(YamlValue::String(text)));
            }
            _ => return self.read_container(value).map(Some),
        };
        self.charge(json_approx_size(&scalar))?;
        Ok(Some(into_yaml_scalar(&scalar)))
    }

    fn read_container(&mut self, value: &Value<'js>) -> Result<YamlValue, ReadError> {
        if self.ancestors.contains(value) {
            return Err(ReadError::Unsupported("cyclic object value"));
        }
        if self.ancestors.len() >= MAX_RESULT_DEPTH {
            return Err(ReadError::Unsupported("result is nested too deeply"));
        }
        self.charge(2)?;
        self.ancestors.push(value.clone());
        let converted = if let Some(items) = value.as_array() {
            let mut sequence = Vec::new();
            for index in 0..items.len() {
                // Array holes and omitted values become null, as in JSON.
                let item = match self.read(&items.get(index)?)? {
                    Some(item) => item,
                    None => {
                        self.charge(4)?;
                        YamlValue::Null
                    }
                };
                sequence.push(item);
            }
            YamlValue::Sequence(sequence)
        } else {
            let mut mapping = Mapping::new();
            for property in value.get::<Object<'js>>()?.props::<JsString<'js>, Value<'js>>() {
                let (key, value) = property?;
                if let Some(value) = self.read(&value)? {
                    let key = js_text(key)?;
                    self.charge(key.len() + 4)?;
                    mapping.insert(YamlValue::String(key), value);
                }
            }
            YamlValue::Mapping(mapping)
        };
        self.ancestors.pop();
        Ok(converted)
    }

    const fn charge(&mut self, bytes: usize) -> Result<(), ReadError> {
        self.size += bytes;
        if self.size > MAX_JSON_SIZE {
            Err(ReadError::TooLarge)
        } else {
            Ok(())
        }
    }
}

fn into_yaml_scalar(value: &JsonValue) -> YamlValue {
    // QuickJS can store computed integers as floats, but Mihomo rejects ports like 27295.0.
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    match value {
        JsonValue::Bool(b) => YamlValue::Bool(*b),
        JsonValue::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(i), _) => YamlValue::from(i),
            (None, Some(f)) if f.abs() <= MAX_SAFE_INTEGER && f.fract() == 0.0 => YamlValue::from(f as i64),
            (None, f) => f.map_or(YamlValue::Null, YamlValue::from),
        },
        _ => YamlValue::Null,
    }
}

/// Serialized-size estimate without building the serialized string; a DoS guard, not an exact byte count.
fn json_approx_size(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::String(s) => s.len() + 2,
        serde_json::Value::Object(map) => map
            .iter()
            .map(|(key, value)| key.len() + 4 + json_approx_size(value))
            .sum(),
        serde_json::Value::Array(items) => items.iter().map(json_approx_size).sum(),
        serde_json::Value::Number(n) => {
            if let Some(n) = n.as_u64() {
                n.checked_ilog10().unwrap_or(0) as usize + 1
            } else if let Some(n) = n.as_i64() {
                n.unsigned_abs().checked_ilog10().unwrap_or(0) as usize + 2
            } else {
                n.to_string().len()
            }
        }
        serde_json::Value::Bool(_) | serde_json::Value::Null => 4,
    }
}

fn escape_profile_name(name: &str) -> Option<String> {
    if name.len() > MAX_PROFILE_NAME_BYTES {
        return None;
    }
    let escaped = name
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    (escaped.len() <= MAX_PROFILE_NAME_BYTES).then(|| escaped.into())
}

#[cfg(test)]
mod tests {
    use super::{EvalOutcome, MAX_JSON_SIZE, MainDeclaration, SCRIPT_TIMEOUT, eval_script, execute, validate};
    use serde_json::json;
    use std::time::{Duration, Instant};

    fn run(script: &str, config: &serde_json::Value) -> EvalOutcome {
        eval_script(script, config, "profile", Instant::now() + SCRIPT_TIMEOUT)
    }

    #[test]
    fn profile_name_limit_counts_escaped_bytes() {
        assert!(super::escape_profile_name(&"订阅".repeat(171)).is_none());
        assert!(super::escape_profile_name(&"'".repeat(512)).is_some());
        assert!(super::escape_profile_name(&"'".repeat(513)).is_none());
    }

    #[test]
    fn computed_listener_port_is_an_integer_without_rounding_other_numbers() {
        let (result, _) = run(
            r"function main() {
                const port = 20000 + ((-1 >>> 0) % 10000);
                return { listeners: [{ port }], ratio: 1.25, large: 2 ** 53 };
            }",
            &json!({}),
        );
        let config = result.unwrap();
        assert_eq!(config["listeners"][0]["port"].as_u64(), Some(27295));
        assert_eq!(config["ratio"].as_f64(), Some(1.25));
        assert!(config["large"].is_f64());
    }

    #[test]
    fn numeric_size_matches_the_rendered_number() {
        for number in [
            0.into(),
            10.into(),
            (-10).into(),
            i64::MIN.into(),
            u64::MAX.into(),
            json!(1.25),
        ] {
            assert_eq!(super::json_approx_size(&number), number.to_string().len());
        }
    }

    #[test]
    fn console_entries_survive_a_script_error() {
        let (result, logs) = run(
            "function main() { console.log(1); console.warn(2); throw Error(); }",
            &json!({}),
        );
        assert!(result.is_err());
        assert_eq!(logs, [("log".into(), "1".into()), ("warn".into(), "2".into())]);
    }

    #[test]
    fn validation_checks_the_evaluated_main_binding() {
        assert_eq!(
            validate("const  main = config => config;"),
            Ok(MainDeclaration::Present)
        );
        assert_eq!(validate("// function main goes here"), Ok(MainDeclaration::Missing));
        assert_eq!(validate("const main = 42;"), Ok(MainDeclaration::Missing));
    }

    #[test]
    fn validation_stops_an_endless_loop() {
        assert!(validate("while (true) {}").is_err());
    }

    #[test]
    fn validation_supports_console_methods_at_top_level() {
        assert_eq!(
            validate("console.warn('setup'); console.table([1]); function main(config) { return config; }"),
            Ok(MainDeclaration::Present)
        );
    }

    #[test]
    fn validation_distinguishes_missing_main_from_evaluation_failure() {
        assert_eq!(
            validate("console.log('setup'); const main = config => config;"),
            Ok(MainDeclaration::Present)
        );
        assert_eq!(validate("console.log('setup');"), Ok(MainDeclaration::Missing));
        assert!(validate("throw new Error('setup failed'); function main(config) { return config; }").is_err());
    }

    #[test]
    fn main_mutates_the_config_and_receives_the_profile_name() {
        let (result, logs) = eval_script(
            "function main(config, profileName) {
                config.rules.unshift('DOMAIN,a.com,DIRECT');
                config['profile-name'] = profileName;
                return config;
            } // trailing comment",
            &json!({"port": 7890, "rules": ["MATCH,香港 🇭🇰"]}),
            "it's\\a\n名",
            Instant::now() + SCRIPT_TIMEOUT,
        );
        let expected = json!({
            "port": 7890,
            "rules": ["DOMAIN,a.com,DIRECT", "MATCH,香港 🇭🇰"],
            "profile-name": "it's\\a\n名",
        });
        assert_eq!(serde_json::to_value(result.unwrap()).unwrap(), expected);
        assert!(logs.is_empty());
    }

    #[test]
    fn scripts_run_in_sloppy_mode() {
        let (result, _) = run("function main() { leaked = 010; return { leaked }; }", &json!({}));
        assert_eq!(result.unwrap()["leaked"].as_u64(), Some(8));
    }

    #[test]
    fn numbers_keep_their_type_and_exact_value() {
        let config = json!({"int": -5, "float": 0.1, "max": 9_007_199_254_740_991_i64, "tiny": 5e-324});
        let (result, _) = run("function main(c) { return {...c, sum: 0.1 + 0.2, nan: NaN}; }", &config);
        let result = result.unwrap();
        assert_eq!(result["int"].as_i64(), Some(-5));
        assert_eq!(result["float"].as_f64(), Some(0.1));
        assert_eq!(result["max"].as_i64(), Some(9_007_199_254_740_991));
        assert_eq!(result["tiny"].as_f64(), Some(5e-324));
        assert_eq!(result["sum"].as_f64(), Some(0.1 + 0.2));
        assert!(result["nan"].is_null());
    }

    #[test]
    fn sliced_emoji_do_not_fail_the_script() {
        let (result, _) = run(
            "function main(c) { return { a: c.name.slice(0, 1) + 'x' }; }",
            &json!({"name": "🇭🇰"}),
        );
        assert_eq!(result.unwrap()["a"].as_str(), Some("\\uD83Cx"));
    }

    #[test]
    fn results_that_are_not_mappings_are_rejected() {
        for script in ["return 1", "return null", "return 'x'", "", "return main"] {
            let (result, _) = run(&format!("function main() {{ {script} }}"), &json!({}));
            assert_eq!(result.unwrap_err(), "main function should return object", "{script}");
        }
        for script in ["return [1]", "const a = {}; a.a = a; return a", "return { a: 1n }"] {
            let (result, _) = run(&format!("function main() {{ {script} }}"), &json!({}));
            assert_eq!(result.unwrap_err(), "Script execution failed", "{script}");
        }
    }

    #[test]
    fn oversized_results_are_rejected() {
        for script in [
            "return { a: 'x'.repeat(11 * 1024 * 1024) }",
            "return { a: new Array(4e9) }",
            // Shared references that would expand to 2^40 leaves.
            "let o = {}; for (let i = 0; i < 40; i++) o = { a: o, b: o }; return o",
        ] {
            let (result, _) = run(&format!("function main() {{ {script} }}"), &json!({}));
            assert_eq!(
                result.unwrap_err(),
                "Script result exceeds maximum allowed size",
                "{script}"
            );
        }
    }

    #[test]
    fn console_output_is_limited_by_count_and_size() {
        let (result, logs) = run(
            "function main() { for (let i = 0; i < 1001; i++) console.log(i); }",
            &json!({}),
        );
        assert!(result.is_err());
        assert_eq!(logs.len(), 1000);

        let (result, logs) = run(
            "function main() {
                console.info('kept');
                try { console.log('x'.repeat(1024 * 1024)); } catch (error) { return { error }; }
            }",
            &json!({}),
        );
        assert_eq!(result.unwrap()["error"].as_str(), Some("Maximum output size exceeded"));
        assert_eq!(logs, [("info".into(), "\"kept\"".into())]);
    }

    #[test]
    fn scripts_cannot_outlive_their_deadline() {
        for body in [
            "while (true) {}",
            "while (true) { try { while (true) {} } catch {} finally { continue; } }",
            "const f = () => { try { f(); } finally { f(); } }; f()",
            "/(a+)+$/.test('a'.repeat(64) + 'b')",
            "return { get a() { while (true) {} } }",
            "throw { toString() { while (true) {} } }",
        ] {
            let started = Instant::now();
            let (result, logs) = eval_script(
                &format!("function main() {{ console.log('started'); {body} }}"),
                &json!({}),
                "profile",
                started + Duration::from_millis(100),
            );
            assert_eq!(result.unwrap_err(), super::TIMED_OUT, "{body}");
            assert_eq!(logs.len(), 1, "{body}");
            assert!(started.elapsed() < Duration::from_secs(3), "{body}");
        }
    }

    #[test]
    fn operation_limit_applies_without_a_deadline() {
        let deadline = Instant::now() + Duration::from_secs(3600);
        let (result, _) = eval_script("while (true) {}", &json!({}), "profile", deadline);
        assert_eq!(result.unwrap_err(), "script exceeded the operation limit");
    }

    #[test]
    fn runaway_recursion_and_allocation_fail_cleanly() {
        let (result, _) = run(
            "function f() { return f(); }
             function main() { try { f(); } catch (e) { return { caught: e instanceof RangeError }; } }",
            &json!({}),
        );
        assert_eq!(result.unwrap()["caught"].as_bool(), Some(true));
        let (result, _) = run(
            "function main() { const a = []; while (true) a.push(new Array(100000).fill(1)); }",
            &json!({}),
        );
        assert!(result.is_err());
    }

    #[test]
    fn validation_reports_the_error_and_its_location() {
        let error = validate("const a = 1;\nconst = 2;").unwrap_err();
        assert!(
            error.starts_with("SyntaxError: ") && error.contains("script:2:"),
            "{error}"
        );
        assert_eq!(validate("throw 'plain'"), Err("plain".to_owned()));
    }

    #[tokio::test]
    async fn execute_stops_an_endless_loop_and_keeps_its_logs() {
        // Logs only reach the caller when the script thread itself returns.
        let (result, logs) = execute(
            "console.log('before'); while (true) {}".into(),
            json!({}),
            "profile".into(),
        )
        .await;
        assert!(result.is_err());
        assert_eq!(logs, [("log".into(), "\"before\"".into())]);
    }

    #[tokio::test]
    async fn execute_rejects_an_oversized_config() {
        let config = json!({"a": "x".repeat(MAX_JSON_SIZE)});
        let (result, _) = execute("function main(c) { return c; }".into(), config, "profile".into()).await;
        assert_eq!(result.unwrap_err(), "Configuration size exceeds maximum allowed size");
    }
}
