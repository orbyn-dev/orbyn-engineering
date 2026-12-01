//! The fixed script text a page check runs inside the page, and the parsers for what it hands back.
//!
//! Plain Rust, compiled on every OS and tested without a JS engine. No request text is ever
//! interpolated into these scripts except the probe, which `wrap_probe` embeds as a whole
//! expression (the service's own constant, never page or user text).
// Until the OS slices call these, the constants and parsers are used by tests only.
#![allow(dead_code)]

use super::PageMeasures;

/// The most console lines one answer carries: the page's own ring size, so the service cuts and counts the rest.
pub const MAX_CONSOLE_LINES: usize = 40;
/// The most characters one console line carries.
pub const MAX_CONSOLE_LINE_CHARS: usize = 300;
/// The longest probe text accepted, in bytes.
pub const MAX_PROBE_TEXT_BYTES: usize = 64 * 1024;

/// A document-start script: records `console.error` calls, uncaught errors and unhandled
/// rejections as one string each in `window.__orbynConsole` (non-enumerable; at most 40 lines of at
/// most 300 characters), and still calls the original `console.error`.
pub const INSTALL: &str = r#"(function(){try{
if(Object.prototype.hasOwnProperty.call(window,'__orbynConsole'))return;
var lines=[];
Object.defineProperty(window,'__orbynConsole',{value:lines,enumerable:false,configurable:true,writable:false});
function add(text){try{
var s=String(text);
if(s.length>300)s=s.slice(0,300);
if(lines.length<40)lines.push(s);
}catch(e){}}
function show(x){try{
if(typeof x==='string')return x;
if(x&&typeof x==='object'&&typeof x.message==='string')return x.message;
return String(x);
}catch(e){return '[unprintable]';}}
var original=console.error;
console.error=function(){
try{add(Array.prototype.map.call(arguments,show).join(' '));}catch(e){}
return original.apply(this,arguments);
};
window.addEventListener('error',function(event){
add('Uncaught: '+((event&&event.message)||'error'));
});
window.addEventListener('unhandledrejection',function(event){
add('Unhandled rejection: '+show(event&&event.reason));
});
}catch(e){}})();"#;

/// An expression returning the recorded console lines as a JSON string (`"[]"` when none).
pub const READ_CONSOLE: &str = r#"(function(){try{
var lines=window.__orbynConsole;
return JSON.stringify(Array.isArray(lines)?lines:[]);
}catch(e){return '[]';}})()"#;

/// An expression returning the page's measures as a JSON string. A value the page does not
/// expose is `null`, never `0`.
pub const MEASURE: &str = r#"(function(){try{
function whole(v){return typeof v==='number'&&isFinite(v)&&v>0?Math.round(v):0;}
function size(entry){return whole(entry.transferSize)||whole(entry.encodedBodySize)||whole(entry.decodedBodySize);}
var total=0,js=0;
var navigation=performance.getEntriesByType('navigation')[0];
if(navigation)total+=size(navigation);
var resources=performance.getEntriesByType('resource');
for(var i=0;i<resources.length;i++){
var entry=resources[i],bytes=size(entry);
total+=bytes;
if(entry.initiatorType==='script'||/\.m?js([?#]|$)/i.test(String(entry.name)))js+=bytes;
}
var lcp=null;
try{
var observer=new PerformanceObserver(function(){});
observer.observe({type:'largest-contentful-paint',buffered:true});
var records=observer.takeRecords();
observer.disconnect();
if(records.length)lcp=Math.round(records[records.length-1].startTime);
}catch(e){lcp=null;}
return JSON.stringify({
total_bytes:total>0?total:null,
js_bytes:total>0?js:null,
dom_nodes:Math.round(document.getElementsByTagName('*').length),
lcp_ms:lcp
});
}catch(e){return JSON.stringify({total_bytes:null,js_bytes:null,dom_nodes:null,lcp_ms:null});}})()"#;

/// The probe wrapped as one expression returning a JSON string: the probe's value, or
/// `{"__probe_error": "..."}` when it throws. Refuses text over 64 KiB.
pub fn wrap_probe(text: &str) -> Result<String, String> {
    if text.len() > MAX_PROBE_TEXT_BYTES {
        return Err("The probe is larger than the limit.".to_owned());
    }
    Ok(format!(
        "(function(){{try{{return JSON.stringify(({text}));}}catch(e){{return JSON.stringify({{\"__probe_error\":String(e)}});}}}})()"
    ))
}

/// The console lines from the page's JSON string: strings only, at most 40, each cut to 300
/// characters. Bad JSON or a non-array is no lines.
pub fn parse_console(json: &str) -> Vec<String> {
    let Ok(serde_json::Value::Array(entries)) = serde_json::from_str::<serde_json::Value>(json)
    else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(serde_json::Value::as_str)
        .take(MAX_CONSOLE_LINES)
        .map(|line| line.chars().take(MAX_CONSOLE_LINE_CHARS).collect())
        .collect()
}

/// The measures from the page's JSON string. A field that is not a whole non-negative number is
/// `None`; so is every field of unreadable JSON.
pub fn parse_measures(json: &str) -> PageMeasures {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    let field = |key: &str| value.get(key).and_then(serde_json::Value::as_u64);
    PageMeasures {
        total_bytes: field("total_bytes"),
        js_bytes: field("js_bytes"),
        dom_nodes: field("dom_nodes"),
        lcp_ms: field("lcp_ms"),
    }
}

/// The probe's value from the page's JSON string; `None` when it is over `max_bytes` or not JSON.
pub fn parse_probe(json: &str, max_bytes: usize) -> Option<serde_json::Value> {
    if json.len() > max_bytes {
        return None;
    }
    serde_json::from_str(json).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_keeps_strings_only_and_cuts_count_and_length() {
        let long = "x".repeat(500);
        let json = serde_json::json!(["a", 1, null, long, {"k": "v"}]).to_string();
        let lines = parse_console(&json);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "a");
        assert_eq!(lines[1].chars().count(), MAX_CONSOLE_LINE_CHARS);
        let many = serde_json::Value::Array(vec!["e".into(); 50]).to_string();
        assert_eq!(parse_console(&many).len(), MAX_CONSOLE_LINES);
    }

    #[test]
    fn console_never_panics_on_bad_input() {
        assert!(parse_console("not json").is_empty());
        assert!(parse_console("").is_empty());
        assert!(parse_console("{\"a\":1}").is_empty());
        assert!(parse_console("null").is_empty());
    }

    #[test]
    fn console_cut_respects_multibyte_characters() {
        let json = serde_json::json!(["é".repeat(400)]).to_string();
        let lines = parse_console(&json);
        assert_eq!(lines[0].chars().count(), MAX_CONSOLE_LINE_CHARS);
    }

    #[test]
    fn measures_are_whole_numbers_or_none() {
        let m = parse_measures(
            r#"{"total_bytes":1200,"js_bytes":300,"dom_nodes":42,"lcp_ms":null}"#,
        );
        assert_eq!(m.total_bytes, Some(1200));
        assert_eq!(m.js_bytes, Some(300));
        assert_eq!(m.dom_nodes, Some(42));
        assert_eq!(m.lcp_ms, None);
    }

    #[test]
    fn a_bad_measure_is_none_never_zero() {
        let m = parse_measures(
            r#"{"total_bytes":-5,"js_bytes":1.5,"dom_nodes":"7","lcp_ms":true}"#,
        );
        assert_eq!(m, PageMeasures::default());
        assert_eq!(parse_measures("garbage"), PageMeasures::default());
        assert_eq!(parse_measures("[1,2]"), PageMeasures::default());
        assert_eq!(parse_measures("{}"), PageMeasures::default());
    }

    #[test]
    fn probe_is_kept_within_the_limit_and_dropped_otherwise() {
        assert_eq!(
            parse_probe(r#"{"a":[1,2]}"#, 100),
            Some(serde_json::json!({"a": [1, 2]}))
        );
        assert_eq!(parse_probe("null", 100), Some(serde_json::Value::Null));
        assert!(parse_probe(r#"{"a":"long enough"}"#, 5).is_none());
        assert!(parse_probe("not json", 100).is_none());
        assert!(parse_probe("", 100).is_none());
    }

    #[test]
    fn the_probe_is_wrapped_as_one_guarded_expression() {
        let wrapped = wrap_probe("document.title").unwrap();
        assert_eq!(
            wrapped,
            "(function(){try{return JSON.stringify((document.title));}catch(e){return JSON.stringify({\"__probe_error\":String(e)});}})()"
        );
        assert!(wrap_probe(&"x".repeat(MAX_PROBE_TEXT_BYTES)).is_ok());
        assert!(wrap_probe(&"x".repeat(MAX_PROBE_TEXT_BYTES + 1)).is_err());
    }

    #[test]
    fn the_fixed_scripts_hold_the_limits_the_parsers_expect() {
        assert!(INSTALL.contains("__orbynConsole"));
        assert!(INSTALL.contains("enumerable:false"));
        assert!(INSTALL.contains("300") && INSTALL.contains("40"));
        assert!(READ_CONSOLE.contains("__orbynConsole"));
        for key in ["total_bytes", "js_bytes", "dom_nodes", "lcp_ms"] {
            assert!(MEASURE.contains(key));
        }
    }
}
