//! Sandboxed JavaScript Bytecode VM with closures, RegExp, Map/Set, JSON, stdlib, Promise microtasks, and live DOM/BOM bindings.

use crate::ast::{BinOp, Binding};
use crate::compiler::{CompiledFunc, Compiler, Op};
use crate::lexer::tokenize;
use crate::parser::parse_program;
use crate::regex::{expand_replacement, regex_exec, regex_find_all, regex_test};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};
use tiwut_dom::dom::{
    collect_form_submission, encode_form_urlencoded, find_form_for_element, Document, NodeId,
    NodeKind,
};
use tiwut_dom::{matches_selector_str, parse_fragment, parse_html_with_scripting};

const DEFAULT_FUEL: usize = 2_000_000;
const MAX_CALL_DEPTH: usize = 128;

#[derive(Clone)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Regex(String, String),
    Array(Rc<RefCell<Vec<Value>>>),
    Object(Rc<RefCell<JsObj>>),
    Function(Rc<JsFunc>),
    BoundFn(Box<Value>, Box<Value>, Vec<Value>),
    NativeFn(NativeFnKind),
    DomNode(NodeId),
    DomStyle(NodeId),
    DomClassList(NodeId),
    ParsedDoc(Rc<RefCell<Document>>),
    ParsedDomNode(Rc<RefCell<Document>>, NodeId),
    IntersectionObserverObj(Rc<RefCell<IntersectionObserverState>>),
    TreeWalkerObj(Rc<RefCell<TreeWalkerState>>),
    DocumentObj,
    WindowObj,
    LocationObj,
    NavigatorObj,
    HistoryObj,
    StorageObj(bool),
    ConsoleObj,
    MathObj,
    JsonObj,
    Promise(Rc<RefCell<PromiseState>>),
    MapObj(Rc<RefCell<Vec<(Value, Value)>>>),
    SetObj(Rc<RefCell<Vec<Value>>>),
}

#[derive(Clone)]
pub struct IntersectionObserverState {
    pub callback: Value,
    pub pending_targets: Vec<Value>,
    pub scheduled: bool,
}

#[derive(Clone)]
pub struct TreeWalkerState {
    pub nodes: Vec<NodeId>,
    pub idx: usize,
}

#[derive(Clone, Default)]
pub struct JsObj {
    pub props: HashMap<String, Value>,
    pub proto: Option<Rc<RefCell<JsObj>>>,
}

#[derive(Clone)]
pub struct JsFunc {
    pub func_idx: usize,
    pub env: EnvRef,
    pub props: Rc<RefCell<JsObj>>,
}

#[derive(Clone)]
pub struct PromiseState {
    pub settled: Option<Result<Value, Value>>,
    pub on_fulfilled: Vec<(Option<Value>, Rc<RefCell<PromiseState>>)>,
    pub on_rejected: Vec<(Option<Value>, Rc<RefCell<PromiseState>>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeFnKind {
    ConsoleLog,
    ConsoleWarn,
    ConsoleError,
    ParseInt,
    ParseFloat,
    IsNaN,
    IsFinite,
    NumberCtor,
    StringCtor,
    StringFromCharCode,
    BoolCtor,
    ArrayIsArray,
    ArrayFrom,
    ObjectKeys,
    ObjectValues,
    ObjectEntries,
    ObjectAssign,
    ObjectCreate,
    ObjectDefineProperty,
    ObjectHasOwn,
    ObjectGetOwnPropNames,
    ObjectFreeze,
    JsonParse,
    JsonStringify,
    DateNow,
    SetTimeout,
    ClearTimeout,
    SetInterval,
    ClearInterval,
    RequestAnimationFrame,
    Fetch,
    PromiseResolve,
    PromiseReject,
    MathMethod(&'static str),
    EncodeURIComponent,
    DecodeURIComponent,
    EncodeURI,
    DecodeURI,
    Btoa,
    Atob,
    RegExpCtor,
    ErrorCtor,
    MapCtor,
    SetCtor,
    UrlCtor,
    UrlSearchParamsCtor,
    DomParserCtor,
    DomParserParse,
    IntersectionObserverCtor,
    CanvasMeasureText,
    CanvasCreateGradient,
    EmptyArray,
    PromiseNoop,
    EventPreventDefault,
    EventStopPropagation,
    WindowOpen,
    Noop,
}

pub type EnvRef = Rc<RefCell<EnvFrame>>;

#[derive(Default)]
pub struct EnvFrame {
    pub vars: HashMap<String, (Value, bool)>,
    pub parent: Option<EnvRef>,
}

impl EnvFrame {
    fn get(&self, name: &str) -> Option<Value> {
        if let Some((v, _)) = self.vars.get(name) {
            return Some(v.clone());
        }
        self.parent.as_ref().and_then(|p| p.borrow().get(name))
    }

    fn set(&mut self, name: &str, val: Value) -> bool {
        if let Some((slot, is_const)) = self.vars.get_mut(name) {
            if !*is_const {
                *slot = val;
            }
            return true;
        }
        if let Some(p) = &self.parent {
            return p.borrow_mut().set(name, val);
        }
        false
    }
}

pub struct PendingTimer {
    pub id: u32,
    pub fire_at_ms: u64,
    pub interval_ms: Option<u64>,
    pub callback: Value,
}

pub struct PendingFetch {
    pub url: String,
    pub resolve_promise: Rc<RefCell<PromiseState>>,
}

#[derive(Debug, Clone)]
pub struct PendingNav {
    pub url: String,
    pub method: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

pub struct JsHost<'a> {
    pub doc: &'a mut Document,
    pub url: String,
    pub dom_dirty: bool,
    pub pending_fetches: Vec<PendingFetch>,
    pub pending_navigations: Vec<PendingNav>,
    pub console_logs: Vec<String>,
    pub cookies: String,
}

impl<'a> JsHost<'a> {
    pub fn new(doc: &'a mut Document, url: String) -> Self {
        Self {
            doc,
            url,
            dom_dirty: false,
            pending_fetches: Vec::new(),
            pending_navigations: Vec::new(),
            console_logs: Vec::new(),
            cookies: String::new(),
        }
    }
}

pub struct JsRuntime {
    pub global: EnvRef,
    pub funcs: Vec<CompiledFunc>,
    pub node_listeners: HashMap<(usize, String), Vec<Value>>,
    pub doc_listeners: HashMap<String, Vec<Value>>,
    pub timers: Vec<PendingTimer>,
    pub next_timer_id: u32,
    pub local_storage: HashMap<String, String>,
    pub session_storage: HashMap<String, String>,
    pub vw: f32,
    pub vh: f32,
    pub dark_mode: bool,
}

impl Default for JsRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl JsRuntime {
    pub fn new() -> Self {
        let global = Rc::new(RefCell::new(EnvFrame::default()));
        {
            let mut g = global.borrow_mut();
            let def = |vars: &mut HashMap<String, (Value, bool)>, k: &str, v: Value| {
                vars.insert(k.to_string(), (v, false));
            };
            def(&mut g.vars, "window", Value::WindowObj);
            def(&mut g.vars, "self", Value::WindowObj);
            def(&mut g.vars, "globalThis", Value::WindowObj);
            def(&mut g.vars, "top", Value::WindowObj);
            def(&mut g.vars, "parent", Value::WindowObj);
            def(&mut g.vars, "document", Value::DocumentObj);
            def(&mut g.vars, "location", Value::LocationObj);
            def(&mut g.vars, "navigator", Value::NavigatorObj);
            def(&mut g.vars, "history", Value::HistoryObj);
            def(&mut g.vars, "localStorage", Value::StorageObj(false));
            def(&mut g.vars, "sessionStorage", Value::StorageObj(true));
            def(&mut g.vars, "console", Value::ConsoleObj);
            def(&mut g.vars, "Math", Value::MathObj);
            def(&mut g.vars, "JSON", Value::JsonObj);
            def(&mut g.vars, "parseInt", Value::NativeFn(NativeFnKind::ParseInt));
            def(&mut g.vars, "parseFloat", Value::NativeFn(NativeFnKind::ParseFloat));
            def(&mut g.vars, "isNaN", Value::NativeFn(NativeFnKind::IsNaN));
            def(&mut g.vars, "isFinite", Value::NativeFn(NativeFnKind::IsFinite));
            def(&mut g.vars, "Number", Value::NativeFn(NativeFnKind::NumberCtor));
            def(&mut g.vars, "Boolean", Value::NativeFn(NativeFnKind::BoolCtor));
            def(&mut g.vars, "setTimeout", Value::NativeFn(NativeFnKind::SetTimeout));
            def(&mut g.vars, "clearTimeout", Value::NativeFn(NativeFnKind::ClearTimeout));
            def(&mut g.vars, "setInterval", Value::NativeFn(NativeFnKind::SetInterval));
            def(&mut g.vars, "clearInterval", Value::NativeFn(NativeFnKind::ClearInterval));
            def(&mut g.vars, "requestAnimationFrame", Value::NativeFn(NativeFnKind::RequestAnimationFrame));
            def(&mut g.vars, "cancelAnimationFrame", Value::NativeFn(NativeFnKind::ClearTimeout));
            def(&mut g.vars, "fetch", Value::NativeFn(NativeFnKind::Fetch));
            def(&mut g.vars, "encodeURIComponent", Value::NativeFn(NativeFnKind::EncodeURIComponent));
            def(&mut g.vars, "decodeURIComponent", Value::NativeFn(NativeFnKind::DecodeURIComponent));
            def(&mut g.vars, "encodeURI", Value::NativeFn(NativeFnKind::EncodeURI));
            def(&mut g.vars, "decodeURI", Value::NativeFn(NativeFnKind::DecodeURI));
            def(&mut g.vars, "escape", Value::NativeFn(NativeFnKind::EncodeURIComponent));
            def(&mut g.vars, "unescape", Value::NativeFn(NativeFnKind::DecodeURIComponent));
            def(&mut g.vars, "btoa", Value::NativeFn(NativeFnKind::Btoa));
            def(&mut g.vars, "atob", Value::NativeFn(NativeFnKind::Atob));
            def(&mut g.vars, "RegExp", Value::NativeFn(NativeFnKind::RegExpCtor));
            def(&mut g.vars, "Error", Value::NativeFn(NativeFnKind::ErrorCtor));
            def(&mut g.vars, "TypeError", Value::NativeFn(NativeFnKind::ErrorCtor));
            def(&mut g.vars, "RangeError", Value::NativeFn(NativeFnKind::ErrorCtor));
            def(&mut g.vars, "SyntaxError", Value::NativeFn(NativeFnKind::ErrorCtor));
            def(&mut g.vars, "Map", Value::NativeFn(NativeFnKind::MapCtor));
            def(&mut g.vars, "Set", Value::NativeFn(NativeFnKind::SetCtor));
            def(&mut g.vars, "URL", Value::NativeFn(NativeFnKind::UrlCtor));
            def(&mut g.vars, "URLSearchParams", Value::NativeFn(NativeFnKind::UrlSearchParamsCtor));
            def(&mut g.vars, "DOMParser", Value::NativeFn(NativeFnKind::DomParserCtor));
            def(&mut g.vars, "IntersectionObserver", Value::NativeFn(NativeFnKind::IntersectionObserverCtor));
            let nf = Rc::new(RefCell::new(JsObj::default()));
            {
                let mut nfm = nf.borrow_mut();
                nfm.props.insert("SHOW_ALL".into(), Value::Number(0xFFFF_FFFFu32 as f64));
                nfm.props.insert("SHOW_ELEMENT".into(), Value::Number(1.0));
                nfm.props.insert("SHOW_TEXT".into(), Value::Number(4.0));
                nfm.props.insert("FILTER_ACCEPT".into(), Value::Number(1.0));
                nfm.props.insert("FILTER_REJECT".into(), Value::Number(2.0));
                nfm.props.insert("FILTER_SKIP".into(), Value::Number(3.0));
            }
            def(&mut g.vars, "NodeFilter", Value::Object(nf));
            def(&mut g.vars, "open", Value::NativeFn(NativeFnKind::WindowOpen));
            def(&mut g.vars, "Infinity", Value::Number(f64::INFINITY));
            def(&mut g.vars, "NaN", Value::Number(f64::NAN));

            let arr_obj = Rc::new(RefCell::new(JsObj::default()));
            arr_obj.borrow_mut().props.insert("isArray".into(), Value::NativeFn(NativeFnKind::ArrayIsArray));
            arr_obj.borrow_mut().props.insert("from".into(), Value::NativeFn(NativeFnKind::ArrayFrom));
            def(&mut g.vars, "Array", Value::Object(arr_obj));

            let str_obj = Rc::new(RefCell::new(JsObj::default()));
            str_obj.borrow_mut().props.insert("fromCharCode".into(), Value::NativeFn(NativeFnKind::StringFromCharCode));
            def(&mut g.vars, "String", Value::Object(str_obj));

            let obj_obj = Rc::new(RefCell::new(JsObj::default()));
            obj_obj.borrow_mut().props.insert("keys".into(), Value::NativeFn(NativeFnKind::ObjectKeys));
            obj_obj.borrow_mut().props.insert("values".into(), Value::NativeFn(NativeFnKind::ObjectValues));
            obj_obj.borrow_mut().props.insert("entries".into(), Value::NativeFn(NativeFnKind::ObjectEntries));
            obj_obj.borrow_mut().props.insert("assign".into(), Value::NativeFn(NativeFnKind::ObjectAssign));
            obj_obj.borrow_mut().props.insert("create".into(), Value::NativeFn(NativeFnKind::ObjectCreate));
            obj_obj.borrow_mut().props.insert("defineProperty".into(), Value::NativeFn(NativeFnKind::ObjectDefineProperty));
            obj_obj.borrow_mut().props.insert("hasOwn".into(), Value::NativeFn(NativeFnKind::ObjectHasOwn));
            obj_obj.borrow_mut().props.insert("getOwnPropertyNames".into(), Value::NativeFn(NativeFnKind::ObjectGetOwnPropNames));
            obj_obj.borrow_mut().props.insert("freeze".into(), Value::NativeFn(NativeFnKind::ObjectFreeze));
            def(&mut g.vars, "Object", Value::Object(obj_obj));

            let date_obj = Rc::new(RefCell::new(JsObj::default()));
            date_obj.borrow_mut().props.insert("now".into(), Value::NativeFn(NativeFnKind::DateNow));
            def(&mut g.vars, "Date", Value::Object(date_obj));

            let prom_obj = Rc::new(RefCell::new(JsObj::default()));
            prom_obj.borrow_mut().props.insert("resolve".into(), Value::NativeFn(NativeFnKind::PromiseResolve));
            prom_obj.borrow_mut().props.insert("reject".into(), Value::NativeFn(NativeFnKind::PromiseReject));
            def(&mut g.vars, "Promise", Value::Object(prom_obj));
        }

        Self {
            global,
            funcs: Vec::new(),
            node_listeners: HashMap::new(),
            doc_listeners: HashMap::new(),
            timers: Vec::new(),
            next_timer_id: 1,
            local_storage: HashMap::new(),
            session_storage: HashMap::new(),
            vw: 1000.0,
            vh: 700.0,
            dark_mode: false,
        }
    }

    pub fn eval(&mut self, src: &str, host: &mut JsHost<'_>) -> Result<Value, String> {
        let tokens = tokenize(src)?;
        let stmts = parse_program(&tokens)?;
        let mut comp = Compiler {
            funcs: std::mem::take(&mut self.funcs),
        };
        let code = comp.compile_program(&stmts);
        self.funcs = comp.funcs;

        let mut fuel = DEFAULT_FUEL;
        let global_env = self.global.clone();
        self.exec_chunk(&code, global_env, Value::WindowObj, &mut fuel, 0, host)
    }

    /// Dispatches an event on `target` bubbling up to `document`. Returns `true` if `preventDefault()` was called.
    pub fn dispatch_node_event(&mut self, target: NodeId, event_name: &str, host: &mut JsHost<'_>) -> bool {
        let evt_obj = Rc::new(RefCell::new(JsObj::default()));
        {
            let mut em = evt_obj.borrow_mut();
            em.props.insert("type".into(), Value::String(event_name.into()));
            em.props.insert("target".into(), Value::DomNode(target));
            em.props.insert("currentTarget".into(), Value::DomNode(target));
            em.props.insert("defaultPrevented".into(), Value::Bool(false));
            em.props.insert("__defaultPrevented".into(), Value::Bool(false));
            em.props.insert("__stopped".into(), Value::Bool(false));
            em.props.insert("preventDefault".into(), Value::NativeFn(NativeFnKind::EventPreventDefault));
            em.props.insert("stopPropagation".into(), Value::NativeFn(NativeFnKind::EventStopPropagation));
            em.props.insert("stopImmediatePropagation".into(), Value::NativeFn(NativeFnKind::EventStopPropagation));
        }

        let mut path = Vec::new();
        let mut cur = Some(target);
        while let Some(id) = cur {
            if host.doc.element(id).is_some() {
                path.push(id);
            }
            cur = host.doc.get(id).parent;
        }

        let mut fuel = DEFAULT_FUEL;
        for nid in path {
            evt_obj.borrow_mut().props.insert("currentTarget".into(), Value::DomNode(nid));

            let inline_attr = host
                .doc
                .element(nid)
                .and_then(|e| e.get_attr(&format!("on{event_name}")))
                .map(|s| s.to_string());
            if let Some(code) = inline_attr {
                if let Ok(tokens) = tokenize(&code) {
                    if let Ok(stmts) = parse_program(&tokens) {
                        let mut comp = Compiler {
                            funcs: std::mem::take(&mut self.funcs),
                        };
                        let ops = comp.compile_program(&stmts);
                        self.funcs = comp.funcs;
                        let inline_env = Rc::new(RefCell::new(EnvFrame {
                            vars: HashMap::new(),
                            parent: Some(self.global.clone()),
                        }));
                        inline_env.borrow_mut().vars.insert("event".into(), (Value::Object(evt_obj.clone()), false));
                        if let Ok(Value::Bool(false)) = self.exec_chunk(&ops, inline_env, Value::DomNode(nid), &mut fuel, 0, host) {
                            let mut em = evt_obj.borrow_mut();
                            em.props.insert("defaultPrevented".into(), Value::Bool(true));
                            em.props.insert("__defaultPrevented".into(), Value::Bool(true));
                        }
                    }
                }
            }

            let listeners = self
                .node_listeners
                .get(&(nid.0, event_name.to_string()))
                .cloned()
                .unwrap_or_default();
            for cb in listeners {
                let _ = self.call_value(cb, Value::DomNode(nid), &[Value::Object(evt_obj.clone())], &mut fuel, 0, host);
            }

            let stopped = evt_obj
                .borrow()
                .props
                .get("__stopped")
                .is_some_and(|v| v.is_truthy());
            if stopped {
                break;
            }
        }

        let stopped = evt_obj.borrow().props.get("__stopped").is_some_and(|v| v.is_truthy());
        if !stopped {
            evt_obj.borrow_mut().props.insert("currentTarget".into(), Value::DocumentObj);
            let dlisteners = self.doc_listeners.get(event_name).cloned().unwrap_or_default();
            for cb in dlisteners {
                let _ = self.call_value(cb, Value::DocumentObj, &[Value::Object(evt_obj.clone())], &mut fuel, 0, host);
            }
        }

        evt_obj
            .borrow()
            .props
            .get("__defaultPrevented")
            .is_some_and(|v| v.is_truthy())
    }

    pub fn dispatch_document_event(&mut self, event_name: &str, host: &mut JsHost<'_>) {
        let listeners = self.doc_listeners.get(event_name).cloned().unwrap_or_default();
        if listeners.is_empty() {
            return;
        }
        let evt_obj = Rc::new(RefCell::new(JsObj::default()));
        evt_obj.borrow_mut().props.insert("type".into(), Value::String(event_name.into()));
        evt_obj.borrow_mut().props.insert("target".into(), Value::DocumentObj);
        evt_obj.borrow_mut().props.insert("preventDefault".into(), Value::NativeFn(NativeFnKind::EventPreventDefault));
        evt_obj.borrow_mut().props.insert("stopPropagation".into(), Value::NativeFn(NativeFnKind::EventStopPropagation));
        let mut fuel = DEFAULT_FUEL;
        for cb in listeners {
            if let Err(err) = self.call_value(cb, Value::DocumentObj, &[Value::Object(evt_obj.clone())], &mut fuel, 0, host) {
                host.console_logs.push(format!("[js-error:{event_name}] {err}"));
            }
        }
    }

    pub fn tick_timers(&mut self, now_ms: u64, host: &mut JsHost<'_>) {
        let mut due = Vec::new();
        let mut keep = Vec::new();
        for t in self.timers.drain(..) {
            if t.fire_at_ms <= now_ms {
                due.push(t.callback.clone());
                if let Some(iv) = t.interval_ms {
                    keep.push(PendingTimer {
                        id: t.id,
                        fire_at_ms: now_ms + iv.max(10),
                        interval_ms: Some(iv),
                        callback: t.callback,
                    });
                }
            } else {
                keep.push(t);
            }
        }
        self.timers = keep;
        let mut fuel = DEFAULT_FUEL;
        for cb in due {
            if let Err(err) = self.call_value(cb, Value::WindowObj, &[], &mut fuel, 0, host) {
                host.console_logs.push(format!("[js-error:timer] {err}"));
            }
        }
    }

    pub fn resolve_fetch(&mut self, promise: Rc<RefCell<PromiseState>>, text: String, status: u16, host: &mut JsHost<'_>) {
        let resp = Rc::new(RefCell::new(JsObj::default()));
        {
            let mut r = resp.borrow_mut();
            r.props.insert("ok".into(), Value::Bool((200..300).contains(&status)));
            r.props.insert("status".into(), Value::Number(status as f64));
            r.props.insert("_text".into(), Value::String(text));
        }
        let mut fuel = DEFAULT_FUEL;
        self.settle_promise(promise, Ok(Value::Object(resp)), &mut fuel, 0, host);
    }

    fn settle_promise(
        &mut self,
        promise: Rc<RefCell<PromiseState>>,
        outcome: Result<Value, Value>,
        fuel: &mut usize,
        depth: usize,
        host: &mut JsHost<'_>,
    ) {
        if depth > MAX_CALL_DEPTH {
            return;
        }
        if let Ok(Value::Promise(inner)) = outcome {
            let inner_settled = inner.borrow().settled.clone();
            if let Some(res) = inner_settled {
                self.settle_promise(promise, res, fuel, depth + 1, host);
            } else {
                inner.borrow_mut().on_fulfilled.push((None, promise.clone()));
                inner.borrow_mut().on_rejected.push((None, promise));
            }
            return;
        }
        let (ok_cbs, err_cbs) = {
            let mut ps = promise.borrow_mut();
            if ps.settled.is_some() {
                return;
            }
            ps.settled = Some(outcome.clone());
            (std::mem::take(&mut ps.on_fulfilled), std::mem::take(&mut ps.on_rejected))
        };
        match outcome {
            Ok(val) => {
                for (cb_opt, child) in ok_cbs {
                    let next_out = match cb_opt {
                        Some(cb) if matches!(cb, Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _)) => {
                            self.call_value(cb, Value::Undefined, &[val.clone()], fuel, depth + 1, host)
                                .map_err(Value::String)
                        }
                        _ => Ok(val.clone()),
                    };
                    self.settle_promise(child, next_out, fuel, depth + 1, host);
                }
            }
            Err(err_val) => {
                for (cb_opt, child) in err_cbs {
                    let next_out = match cb_opt {
                        Some(cb) if matches!(cb, Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _)) => {
                            self.call_value(cb, Value::Undefined, &[err_val.clone()], fuel, depth + 1, host)
                                .map_err(Value::String)
                        }
                        _ => Err(err_val.clone()),
                    };
                    self.settle_promise(child, next_out, fuel, depth + 1, host);
                }
            }
        }
    }

    fn exec_chunk(
        &mut self,
        code: &[Op],
        env_in: EnvRef,
        this_val: Value,
        fuel: &mut usize,
        depth: usize,
        host: &mut JsHost<'_>,
    ) -> Result<Value, String> {
        if depth > MAX_CALL_DEPTH {
            return Err("Maximum call stack size exceeded".to_string());
        }
        let mut env = env_in;
        let mut stack: Vec<Value> = Vec::with_capacity(64);
        let mut iter_stack: Vec<(Vec<Value>, usize)> = Vec::new();
        let mut try_stack: Vec<(usize, usize)> = Vec::new();
        let mut ip = 0usize;

        while ip < code.len() {
            if *fuel == 0 {
                return Err("Script execution fuel limit exceeded (sandbox protection)".to_string());
            }
            *fuel -= 1;

            let op = code[ip].clone();
            let is_return = matches!(op, Op::Return);
            ip += 1;

            let step_res: Result<(), Value> = (|| {
                match op {
                    Op::PushNum(n) => stack.push(Value::Number(n)),
                    Op::PushStr(s) => stack.push(Value::String(s)),
                    Op::PushRegex(p, f) => stack.push(Value::Regex(p, f)),
                    Op::PushBool(b) => stack.push(Value::Bool(b)),
                    Op::PushNull => stack.push(Value::Null),
                    Op::PushUndef => stack.push(Value::Undefined),
                    Op::PushThis => stack.push(this_val.clone()),
                    Op::LoadVar(name) => {
                        let v = env.borrow().get(&name).unwrap_or(Value::Undefined);
                        stack.push(v);
                    }
                    Op::StoreVar(name) => {
                        let v = stack.last().cloned().unwrap_or(Value::Undefined);
                        if !env.borrow_mut().set(&name, v.clone()) {
                            self.global.borrow_mut().vars.insert(name, (v, false));
                        }
                    }
                    Op::DefVar(name, is_const) => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        env.borrow_mut().vars.insert(name, (v, is_const));
                    }
                    Op::PushScope => {
                        let child = Rc::new(RefCell::new(EnvFrame {
                            vars: HashMap::new(),
                            parent: Some(env.clone()),
                        }));
                        env = child;
                    }
                    Op::PopScope => {
                        let parent = env.borrow().parent.clone();
                        if let Some(p) = parent {
                            env = p;
                        }
                    }
                    Op::MakeArray(n) => {
                        let mut v = Vec::with_capacity(n);
                        for _ in 0..n {
                            v.push(stack.pop().unwrap_or(Value::Undefined));
                        }
                        v.reverse();
                        stack.push(Value::Array(Rc::new(RefCell::new(v))));
                    }
                    Op::ArrayPush => {
                        let item = stack.pop().unwrap_or(Value::Undefined);
                        if let Some(Value::Array(arr)) = stack.last() {
                            arr.borrow_mut().push(item);
                        }
                    }
                    Op::ArraySpread => {
                        let other = stack.pop().unwrap_or(Value::Undefined);
                        if let Some(Value::Array(arr)) = stack.last() {
                            if let Value::Array(src) = other {
                                arr.borrow_mut().extend(src.borrow().iter().cloned());
                            }
                        }
                    }
                    Op::ArraySliceFrom(start) => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        let items = match v {
                            Value::Array(a) => {
                                let b = a.borrow();
                                if start < b.len() { b[start..].to_vec() } else { Vec::new() }
                            }
                            _ => Vec::new(),
                        };
                        stack.push(Value::Array(Rc::new(RefCell::new(items))));
                    }
                    Op::MakeObject => {
                        stack.push(Value::Object(Rc::new(RefCell::new(JsObj::default()))));
                    }
                    Op::ObjSet(k) => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        if let Some(Value::Object(o)) = stack.last() {
                            o.borrow_mut().props.insert(k, v);
                        }
                    }
                    Op::ObjSetComputed => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        let k = stack.pop().unwrap_or(Value::Undefined).to_js_string();
                        if let Some(Value::Object(o)) = stack.last() {
                            o.borrow_mut().props.insert(k, v);
                        }
                    }
                    Op::ObjSpread => {
                        let src = stack.pop().unwrap_or(Value::Undefined);
                        if let (Some(Value::Object(dst)), Value::Object(src_o)) = (stack.last(), src) {
                            for (k, v) in &src_o.borrow().props {
                                dst.borrow_mut().props.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    Op::GetProp(prop, optional) => {
                        let obj = stack.pop().unwrap_or(Value::Undefined);
                        if optional && matches!(obj, Value::Null | Value::Undefined) {
                            stack.push(Value::Undefined);
                        } else {
                            stack.push(self.get_prop(&obj, &prop, host));
                        }
                    }
                    Op::SetProp(prop) => {
                        let val = stack.pop().unwrap_or(Value::Undefined);
                        let obj = stack.pop().unwrap_or(Value::Undefined);
                        self.set_prop(&obj, &prop, val.clone(), host);
                        stack.push(val);
                    }
                    Op::GetIndex(optional) => {
                        let idx = stack.pop().unwrap_or(Value::Undefined);
                        let obj = stack.pop().unwrap_or(Value::Undefined);
                        if optional && matches!(obj, Value::Null | Value::Undefined) {
                            stack.push(Value::Undefined);
                        } else {
                            stack.push(self.get_index(&obj, &idx, host));
                        }
                    }
                    Op::SetIndex => {
                        let val = stack.pop().unwrap_or(Value::Undefined);
                        let idx = stack.pop().unwrap_or(Value::Undefined);
                        let obj = stack.pop().unwrap_or(Value::Undefined);
                        self.set_index(&obj, &idx, val.clone(), host);
                        stack.push(val);
                    }
                    Op::DeleteProp(prop) => {
                        let obj = stack.pop().unwrap_or(Value::Undefined);
                        if let Value::Object(o) = obj {
                            o.borrow_mut().props.remove(&prop);
                        }
                        stack.push(Value::Bool(true));
                    }
                    Op::Neg => {
                        let v = stack.pop().unwrap_or(Value::Undefined).to_number();
                        stack.push(Value::Number(-v));
                    }
                    Op::Pos => {
                        let v = stack.pop().unwrap_or(Value::Undefined).to_number();
                        stack.push(Value::Number(v));
                    }
                    Op::Not => {
                        let v = stack.pop().unwrap_or(Value::Undefined).is_truthy();
                        stack.push(Value::Bool(!v));
                    }
                    Op::BitNot => {
                        let v = stack.pop().unwrap_or(Value::Undefined).to_number() as i32;
                        stack.push(Value::Number((!v) as f64));
                    }
                    Op::TypeOf => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        stack.push(Value::String(v.type_of().to_string()));
                    }
                    Op::Await => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        if let Value::Promise(ref p) = v {
                            if let Some(Ok(ref inner)) = p.borrow().settled {
                                stack.push(inner.clone());
                            } else {
                                stack.push(v);
                            }
                        } else {
                            stack.push(v);
                        }
                    }
                    Op::Bin(bop) => {
                        let r = stack.pop().unwrap_or(Value::Undefined);
                        let l = stack.pop().unwrap_or(Value::Undefined);
                        if matches!(bop, BinOp::In) && matches!(r, Value::WindowObj) {
                            let found = !matches!(self.get_prop(&r, &l.to_js_string(), host), Value::Undefined);
                            stack.push(Value::Bool(found));
                        } else {
                            stack.push(eval_bin(bop, l, r));
                        }
                    }
                    Op::Jump(target) => ip = target,
                    Op::JumpIfFalse(target) => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        if !v.is_truthy() {
                            ip = target;
                        }
                    }
                    Op::JumpIfTrue(target) => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        if v.is_truthy() {
                            ip = target;
                        }
                    }
                    Op::JumpIfNullish(target) => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        if matches!(v, Value::Null | Value::Undefined) {
                            ip = target;
                        }
                    }
                    Op::Dup => {
                        let v = stack.last().cloned().unwrap_or(Value::Undefined);
                        stack.push(v);
                    }
                    Op::Pop => {
                        stack.pop();
                    }
                    Op::Swap => {
                        let n = stack.len();
                        if n >= 2 {
                            stack.swap(n - 1, n - 2);
                        }
                    }
                    Op::MakeClosure(fidx) => {
                        stack.push(Value::Function(Rc::new(JsFunc {
                            func_idx: fidx,
                            env: env.clone(),
                            props: Rc::new(RefCell::new(JsObj::default())),
                        })));
                    }
                    Op::Call(argc) => {
                        let mut args = vec![Value::Undefined; argc];
                        for i in (0..argc).rev() {
                            args[i] = stack.pop().unwrap_or(Value::Undefined);
                        }
                        let callee = stack.pop().unwrap_or(Value::Undefined);
                        let res = self
                            .call_value(callee, Value::WindowObj, &args, fuel, depth + 1, host)
                            .map_err(Value::String)?;
                        stack.push(res);
                    }
                    Op::CallSpread(is_new) => {
                        let arr_v = stack.pop().unwrap_or(Value::Undefined);
                        let callee = stack.pop().unwrap_or(Value::Undefined);
                        let args = match arr_v {
                            Value::Array(a) => a.borrow().clone(),
                            _ => Vec::new(),
                        };
                        let res = if is_new {
                            self.construct_value(callee, &args, fuel, depth + 1, host)
                                .map_err(Value::String)?
                        } else {
                            self.call_value(callee, Value::WindowObj, &args, fuel, depth + 1, host)
                                .map_err(Value::String)?
                        };
                        stack.push(res);
                    }
                    Op::CallMethod(method, argc, optional) => {
                        let mut args = vec![Value::Undefined; argc];
                        for i in (0..argc).rev() {
                            args[i] = stack.pop().unwrap_or(Value::Undefined);
                        }
                        let obj = stack.pop().unwrap_or(Value::Undefined);
                        if optional && matches!(obj, Value::Null | Value::Undefined) {
                            stack.push(Value::Undefined);
                        } else {
                            let res = self
                                .call_method(&obj, &method, &args, fuel, depth + 1, host)
                                .map_err(Value::String)?;
                            stack.push(res);
                        }
                    }
                    Op::CallMethodSpread(method, optional) => {
                        let arr_v = stack.pop().unwrap_or(Value::Undefined);
                        let obj = stack.pop().unwrap_or(Value::Undefined);
                        let args = match arr_v {
                            Value::Array(a) => a.borrow().clone(),
                            _ => Vec::new(),
                        };
                        if optional && matches!(obj, Value::Null | Value::Undefined) {
                            stack.push(Value::Undefined);
                        } else {
                            let res = self
                                .call_method(&obj, &method, &args, fuel, depth + 1, host)
                                .map_err(Value::String)?;
                            stack.push(res);
                        }
                    }
                    Op::New(argc) => {
                        let mut args = vec![Value::Undefined; argc];
                        for i in (0..argc).rev() {
                            args[i] = stack.pop().unwrap_or(Value::Undefined);
                        }
                        let callee = stack.pop().unwrap_or(Value::Undefined);
                        let res = self
                            .construct_value(callee, &args, fuel, depth + 1, host)
                            .map_err(Value::String)?;
                        stack.push(res);
                    }
                    Op::Return => {
                        return Ok(());
                    }
                    Op::PushTry(catch_ip) => try_stack.push((catch_ip, stack.len())),
                    Op::PopTry => {
                        try_stack.pop();
                    }
                    Op::Throw => {
                        let err = stack.pop().unwrap_or(Value::String("Error".into()));
                        return Err(err);
                    }
                    Op::ToIterValues => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        let items = match v {
                            Value::Array(a) => a.borrow().clone(),
                            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
                            Value::SetObj(s) => s.borrow().clone(),
                            Value::MapObj(m) => m
                                .borrow()
                                .iter()
                                .map(|(k, val)| Value::Array(Rc::new(RefCell::new(vec![k.clone(), val.clone()]))))
                                .collect(),
                            _ => Vec::new(),
                        };
                        iter_stack.push((items, 0));
                    }
                    Op::ToIterKeys => {
                        let v = stack.pop().unwrap_or(Value::Undefined);
                        let keys = match v {
                            Value::Object(o) => o.borrow().props.keys().cloned().map(Value::String).collect(),
                            Value::Array(a) => (0..a.borrow().len()).map(|i| Value::String(i.to_string())).collect(),
                            _ => Vec::new(),
                        };
                        iter_stack.push((keys, 0));
                    }
                    Op::IterNext(done_ip) => {
                        if let Some((items, idx)) = iter_stack.last_mut() {
                            if *idx < items.len() {
                                let next_v = items[*idx].clone();
                                *idx += 1;
                                stack.push(next_v);
                            } else {
                                iter_stack.pop();
                                stack.push(Value::Undefined);
                                ip = done_ip;
                            }
                        } else {
                            stack.push(Value::Undefined);
                            ip = done_ip;
                        }
                    }
                }
                Ok(())
            })();

            if is_return {
                return Ok(stack.pop().unwrap_or(Value::Undefined));
            }
            if let Err(thrown) = step_res {
                if let Some((catch_ip, stack_len)) = try_stack.pop() {
                    stack.truncate(stack_len);
                    stack.push(thrown);
                    ip = catch_ip;
                } else {
                    return Err(thrown.to_js_string());
                }
            }
        }
        Ok(Value::Undefined)
    }

    fn construct_value(
        &mut self,
        callee: Value,
        args: &[Value],
        fuel: &mut usize,
        depth: usize,
        host: &mut JsHost<'_>,
    ) -> Result<Value, String> {
        match callee {
            Value::NativeFn(kind) => self.call_native(kind, &Value::Undefined, args, fuel, depth, host),
            Value::Function(f) => {
                let proto = f.props.borrow().props.get("prototype").and_then(|v| match v {
                    Value::Object(o) => Some(o.clone()),
                    _ => None,
                });
                let inst = Rc::new(RefCell::new(JsObj {
                    props: HashMap::new(),
                    proto,
                }));
                let res = self.call_value(Value::Function(f), Value::Object(inst.clone()), args, fuel, depth, host)?;
                if matches!(res, Value::Object(_)) {
                    Ok(res)
                } else {
                    Ok(Value::Object(inst))
                }
            }
            _ => Ok(Value::Object(Rc::new(RefCell::new(JsObj::default())))),
        }
    }

    pub fn call_value(
        &mut self,
        callee: Value,
        this_val: Value,
        args: &[Value],
        fuel: &mut usize,
        depth: usize,
        host: &mut JsHost<'_>,
    ) -> Result<Value, String> {
        match callee {
            Value::Function(f) => {
                let func = self.funcs[f.func_idx].clone();
                let call_env = Rc::new(RefCell::new(EnvFrame {
                    vars: HashMap::new(),
                    parent: Some(f.env.clone()),
                }));
                {
                    let mut env_b = call_env.borrow_mut();
                    env_b.vars.insert(
                        "arguments".into(),
                        (Value::Array(Rc::new(RefCell::new(args.to_vec()))), false),
                    );
                    for (i, p) in func.params.iter().enumerate() {
                        let arg = if p.rest {
                            let tail = if i < args.len() { args[i..].to_vec() } else { Vec::new() };
                            Value::Array(Rc::new(RefCell::new(tail)))
                        } else {
                            args.get(i).cloned().unwrap_or(Value::Undefined)
                        };
                        let slot_name = match &p.binding {
                            Binding::Ident(s) => s.clone(),
                            _ => format!("__arg_{i}"),
                        };
                        env_b.vars.insert(slot_name, (arg, false));
                    }
                }
                self.exec_chunk(&func.code, call_env, this_val, fuel, depth, host)
            }
            Value::BoundFn(target, bound_this, bound_args) => {
                let mut combined = bound_args;
                combined.extend_from_slice(args);
                self.call_value(*target, *bound_this, &combined, fuel, depth, host)
            }
            Value::IntersectionObserverObj(ref state) => {
                let (cb, targets) = {
                    let mut st = state.borrow_mut();
                    st.scheduled = false;
                    (st.callback.clone(), std::mem::take(&mut st.pending_targets))
                };
                if !targets.is_empty() {
                    let entries: Vec<Value> = targets
                        .into_iter()
                        .map(|t| {
                            let entry = Rc::new(RefCell::new(JsObj::default()));
                            let mut em = entry.borrow_mut();
                            em.props.insert("target".into(), t);
                            em.props.insert("isIntersecting".into(), Value::Bool(true));
                            em.props.insert("isVisible".into(), Value::Bool(true));
                            em.props.insert("intersectionRatio".into(), Value::Number(1.0));
                            drop(em);
                            Value::Object(entry)
                        })
                        .collect();
                    let entries_val = Value::Array(Rc::new(RefCell::new(entries)));
                    self.call_value(cb, callee.clone(), &[entries_val, callee], fuel, depth + 1, host)?;
                }
                Ok(Value::Undefined)
            }
            Value::NativeFn(kind) => self.call_native(kind, &this_val, args, fuel, depth, host),
            _ => Ok(Value::Undefined),
        }
    }

    fn call_native(
        &mut self,
        kind: NativeFnKind,
        this_val: &Value,
        args: &[Value],
        fuel: &mut usize,
        depth: usize,
        host: &mut JsHost<'_>,
    ) -> Result<Value, String> {
        let _ = depth;
        match kind {
            NativeFnKind::ConsoleLog | NativeFnKind::ConsoleWarn | NativeFnKind::ConsoleError => {
                let line = args.iter().map(|a| a.to_js_string()).collect::<Vec<_>>().join(" ");
                host.console_logs.push(line);
                Ok(Value::Undefined)
            }
            NativeFnKind::ParseInt => {
                let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let t = s.trim();
                let (t, radix) = if let Some(r) = args.get(1) {
                    (t, (r.to_number() as u32).clamp(2, 36))
                } else if t.starts_with("0x") || t.starts_with("0X") {
                    (&t[2..], 16)
                } else {
                    (t, 10)
                };
                let neg = t.starts_with('-');
                let clean = t.trim_start_matches(['-', '+']);
                let digits: String = clean.chars().take_while(|c| c.is_digit(radix)).collect();
                let val = if digits.is_empty() {
                    f64::NAN
                } else {
                    i64::from_str_radix(&digits, radix)
                        .map(|n| if neg { -(n as f64) } else { n as f64 })
                        .unwrap_or(f64::NAN)
                };
                Ok(Value::Number(val))
            }
            NativeFnKind::ParseFloat => {
                let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                Ok(Value::Number(s.trim().parse::<f64>().unwrap_or(f64::NAN)))
            }
            NativeFnKind::IsNaN => Ok(Value::Bool(args.first().is_none_or(|v| v.to_number().is_nan()))),
            NativeFnKind::IsFinite => Ok(Value::Bool(args.first().is_some_and(|v| v.to_number().is_finite()))),
            NativeFnKind::NumberCtor => Ok(Value::Number(args.first().map(|v| v.to_number()).unwrap_or(0.0))),
            NativeFnKind::StringCtor => Ok(Value::String(args.first().map(|v| v.to_js_string()).unwrap_or_default())),
            NativeFnKind::StringFromCharCode => {
                let s: String = args
                    .iter()
                    .filter_map(|a| char::from_u32(a.to_number() as u32))
                    .collect();
                Ok(Value::String(s))
            }
            NativeFnKind::BoolCtor => Ok(Value::Bool(args.first().is_some_and(|v| v.is_truthy()))),
            NativeFnKind::ArrayIsArray => Ok(Value::Bool(matches!(args.first(), Some(Value::Array(_))))),
            NativeFnKind::ArrayFrom => {
                let mut out = match args.first() {
                    Some(Value::Array(a)) => a.borrow().clone(),
                    Some(Value::String(s)) => s.chars().map(|c| Value::String(c.to_string())).collect(),
                    Some(Value::SetObj(s)) => s.borrow().clone(),
                    Some(Value::MapObj(m)) => m
                        .borrow()
                        .iter()
                        .map(|(k, v)| Value::Array(Rc::new(RefCell::new(vec![k.clone(), v.clone()]))))
                        .collect(),
                    _ => Vec::new(),
                };
                if let Some(map_fn) = args.get(1) {
                    if !matches!(map_fn, Value::Undefined | Value::Null) {
                        let mut mapped = Vec::with_capacity(out.len());
                        for (i, item) in out.into_iter().enumerate() {
                            mapped.push(self.call_value(
                                map_fn.clone(),
                                Value::Undefined,
                                &[item, Value::Number(i as f64)],
                                fuel,
                                depth + 1,
                                host,
                            )?);
                        }
                        out = mapped;
                    }
                }
                Ok(Value::Array(Rc::new(RefCell::new(out))))
            }
            NativeFnKind::ObjectKeys => {
                let keys = match args.first() {
                    Some(Value::Object(o)) => o.borrow().props.keys().cloned().map(Value::String).collect(),
                    _ => Vec::new(),
                };
                Ok(Value::Array(Rc::new(RefCell::new(keys))))
            }
            NativeFnKind::ObjectValues => {
                let vals = match args.first() {
                    Some(Value::Object(o)) => o.borrow().props.values().cloned().collect(),
                    _ => Vec::new(),
                };
                Ok(Value::Array(Rc::new(RefCell::new(vals))))
            }
            NativeFnKind::ObjectEntries => {
                let entries = match args.first() {
                    Some(Value::Object(o)) => o
                        .borrow()
                        .props
                        .iter()
                        .map(|(k, v)| Value::Array(Rc::new(RefCell::new(vec![Value::String(k.clone()), v.clone()]))))
                        .collect(),
                    _ => Vec::new(),
                };
                Ok(Value::Array(Rc::new(RefCell::new(entries))))
            }
            NativeFnKind::ObjectAssign => {
                let Some(Value::Object(target)) = args.first() else {
                    return Ok(Value::Undefined);
                };
                for src in args.iter().skip(1) {
                    if let Value::Object(so) = src {
                        for (k, v) in &so.borrow().props {
                            target.borrow_mut().props.insert(k.clone(), v.clone());
                        }
                    }
                }
                Ok(Value::Object(target.clone()))
            }
            NativeFnKind::ObjectCreate => {
                let proto = match args.first() {
                    Some(Value::Object(o)) => Some(o.clone()),
                    _ => None,
                };
                Ok(Value::Object(Rc::new(RefCell::new(JsObj {
                    props: HashMap::new(),
                    proto,
                }))))
            }
            NativeFnKind::ObjectDefineProperty => {
                if let (Some(Value::Object(o)), Some(k), Some(Value::Object(desc))) =
                    (args.first(), args.get(1).map(|v| v.to_js_string()), args.get(2))
                {
                    if let Some(val) = desc.borrow().props.get("value").cloned() {
                        o.borrow_mut().props.insert(k, val);
                    }
                }
                Ok(args.first().cloned().unwrap_or(Value::Undefined))
            }
            NativeFnKind::ObjectHasOwn => {
                let has = match (args.first(), args.get(1)) {
                    (Some(Value::Object(o)), Some(k)) => o.borrow().props.contains_key(&k.to_js_string()),
                    _ => false,
                };
                Ok(Value::Bool(has))
            }
            NativeFnKind::ObjectGetOwnPropNames => {
                let keys = match args.first() {
                    Some(Value::Object(o)) => o.borrow().props.keys().cloned().map(Value::String).collect(),
                    _ => Vec::new(),
                };
                Ok(Value::Array(Rc::new(RefCell::new(keys))))
            }
            NativeFnKind::ObjectFreeze => Ok(args.first().cloned().unwrap_or(Value::Undefined)),
            NativeFnKind::JsonParse => {
                let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                parse_json(&s)
            }
            NativeFnKind::JsonStringify => {
                let v = args.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::String(stringify_json(&v)))
            }
            NativeFnKind::DateNow => {
                let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as f64;
                Ok(Value::Number(ms))
            }
            NativeFnKind::SetTimeout | NativeFnKind::RequestAnimationFrame | NativeFnKind::SetInterval => {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let delay = if kind == NativeFnKind::RequestAnimationFrame {
                    16
                } else {
                    args.get(1).map(|v| v.to_number().max(0.0) as u64).unwrap_or(0)
                };
                let interval_ms = if kind == NativeFnKind::SetInterval {
                    Some(delay.max(16))
                } else {
                    None
                };
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
                let id = self.next_timer_id;
                self.next_timer_id += 1;
                self.timers.push(PendingTimer {
                    id,
                    fire_at_ms: now + delay,
                    interval_ms,
                    callback: cb,
                });
                Ok(Value::Number(id as f64))
            }
            NativeFnKind::ClearTimeout | NativeFnKind::ClearInterval => {
                if let Some(id) = args.first().map(|v| v.to_number() as u32) {
                    self.timers.retain(|t| t.id != id);
                }
                Ok(Value::Undefined)
            }
            NativeFnKind::Fetch => {
                let url = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let p = Rc::new(RefCell::new(PromiseState {
                    settled: None,
                    on_fulfilled: Vec::new(),
                    on_rejected: Vec::new(),
                }));
                host.pending_fetches.push(PendingFetch {
                    url,
                    resolve_promise: p.clone(),
                });
                Ok(Value::Promise(p))
            }
            NativeFnKind::PromiseResolve => {
                let val = args.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Promise(Rc::new(RefCell::new(PromiseState {
                    settled: Some(Ok(val)),
                    on_fulfilled: Vec::new(),
                    on_rejected: Vec::new(),
                }))))
            }
            NativeFnKind::PromiseReject => {
                let err = args.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Promise(Rc::new(RefCell::new(PromiseState {
                    settled: Some(Err(err)),
                    on_fulfilled: Vec::new(),
                    on_rejected: Vec::new(),
                }))))
            }
            NativeFnKind::MathMethod(m) => {
                let a = args.first().map(|v| v.to_number()).unwrap_or(f64::NAN);
                let b = args.get(1).map(|v| v.to_number()).unwrap_or(f64::NAN);
                let res = match m {
                    "abs" => a.abs(),
                    "floor" => a.floor(),
                    "ceil" => a.ceil(),
                    "round" => a.round(),
                    "trunc" => a.trunc(),
                    "sqrt" => a.sqrt(),
                    "log" => a.ln(),
                    "exp" => a.exp(),
                    "sin" => a.sin(),
                    "cos" => a.cos(),
                    "tan" => a.tan(),
                    "pow" => a.powf(b),
                    "min" => args.iter().map(|v| v.to_number()).fold(f64::INFINITY, f64::min),
                    "max" => args.iter().map(|v| v.to_number()).fold(f64::NEG_INFINITY, f64::max),
                    "random" => {
                        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().subsec_nanos();
                        ((nanos as f64) * 0.6180339887).fract()
                    }
                    _ => f64::NAN,
                };
                Ok(Value::Number(res))
            }
            NativeFnKind::EncodeURIComponent | NativeFnKind::EncodeURI => {
                let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                Ok(Value::String(percent_encode_js(&s, kind == NativeFnKind::EncodeURI)))
            }
            NativeFnKind::DecodeURIComponent | NativeFnKind::DecodeURI => {
                let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                Ok(Value::String(percent_decode_js(&s)))
            }
            NativeFnKind::Btoa => {
                let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                Ok(Value::String(base64_encode(s.as_bytes())))
            }
            NativeFnKind::Atob => {
                let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                Ok(Value::String(base64_decode(&s)))
            }
            NativeFnKind::RegExpCtor => {
                let pat = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let flags = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                Ok(Value::Regex(pat, flags))
            }
            NativeFnKind::ErrorCtor => {
                let msg = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let o = Rc::new(RefCell::new(JsObj::default()));
                o.borrow_mut().props.insert("message".into(), Value::String(msg));
                o.borrow_mut().props.insert("name".into(), Value::String("Error".into()));
                Ok(Value::Object(o))
            }
            NativeFnKind::MapCtor => Ok(Value::MapObj(Rc::new(RefCell::new(Vec::new())))),
            NativeFnKind::SetCtor => {
                let mut vals = Vec::new();
                if let Some(Value::Array(arr)) = args.first() {
                    for x in arr.borrow().iter() {
                        if !vals.iter().any(|v| strict_eq(v, x)) {
                            vals.push(x.clone());
                        }
                    }
                }
                Ok(Value::SetObj(Rc::new(RefCell::new(vals))))
            }
            NativeFnKind::UrlCtor => {
                let raw_input = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let raw = if let Some(base) = args.get(1).map(|v| v.to_js_string()).filter(|s| !s.is_empty()) {
                    resolve_url_with_base(&raw_input, &base)
                } else {
                    raw_input
                };
                let parts = split_url_parts(&raw);
                let o = Rc::new(RefCell::new(JsObj::default()));
                let mut om = o.borrow_mut();
                om.props.insert("href".into(), Value::String(raw));
                om.props.insert("protocol".into(), Value::String(parts.0));
                om.props.insert("host".into(), Value::String(parts.1));
                om.props.insert("hostname".into(), Value::String(parts.2));
                om.props.insert("pathname".into(), Value::String(parts.3));
                om.props.insert("search".into(), Value::String(parts.4));
                om.props.insert("hash".into(), Value::String(parts.5));
                om.props.insert("origin".into(), Value::String(parts.6));
                drop(om);
                Ok(Value::Object(o))
            }
            NativeFnKind::UrlSearchParamsCtor => {
                let raw = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let map = Rc::new(RefCell::new(Vec::new()));
                for pair in raw.trim_start_matches('?').split('&') {
                    if pair.is_empty() {
                        continue;
                    }
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    map.borrow_mut().push((
                        Value::String(percent_decode_js(&k.replace('+', " "))),
                        Value::String(percent_decode_js(&v.replace('+', " "))),
                    ));
                }
                Ok(Value::MapObj(map))
            }
            NativeFnKind::DomParserCtor => {
                let p = Rc::new(RefCell::new(JsObj::default()));
                p.borrow_mut().props.insert("parseFromString".into(), Value::NativeFn(NativeFnKind::DomParserParse));
                Ok(Value::Object(p))
            }
            NativeFnKind::DomParserParse => {
                let html = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let doc = parse_html_with_scripting(&html, true);
                Ok(Value::ParsedDoc(Rc::new(RefCell::new(doc))))
            }
            NativeFnKind::IntersectionObserverCtor => {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::IntersectionObserverObj(Rc::new(RefCell::new(
                    IntersectionObserverState {
                        callback: cb,
                        pending_targets: Vec::new(),
                        scheduled: false,
                    },
                ))))
            }
            NativeFnKind::CanvasMeasureText => {
                let o = Rc::new(RefCell::new(JsObj::default()));
                o.borrow_mut().props.insert("width".into(), Value::Number(0.0));
                Ok(Value::Object(o))
            }
            NativeFnKind::CanvasCreateGradient => {
                let o = Rc::new(RefCell::new(JsObj::default()));
                o.borrow_mut().props.insert("addColorStop".into(), Value::NativeFn(NativeFnKind::Noop));
                Ok(Value::Object(o))
            }
            NativeFnKind::EmptyArray => Ok(Value::Array(Rc::new(RefCell::new(Vec::new())))),
            NativeFnKind::PromiseNoop => Ok(Value::Promise(Rc::new(RefCell::new(PromiseState {
                settled: Some(Ok(Value::Undefined)),
                on_fulfilled: Vec::new(),
                on_rejected: Vec::new(),
            })))),
            NativeFnKind::EventPreventDefault => {
                if let Value::Object(o) = this_val {
                    let mut om = o.borrow_mut();
                    om.props.insert("defaultPrevented".into(), Value::Bool(true));
                    om.props.insert("__defaultPrevented".into(), Value::Bool(true));
                }
                Ok(Value::Undefined)
            }
            NativeFnKind::EventStopPropagation => {
                if let Value::Object(o) = this_val {
                    o.borrow_mut().props.insert("__stopped".into(), Value::Bool(true));
                }
                Ok(Value::Undefined)
            }
            NativeFnKind::WindowOpen => {
                let url = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                if !url.is_empty() && !url.starts_with("javascript:") {
                    host.pending_navigations.push(PendingNav {
                        url,
                        method: "GET".into(),
                        content_type: String::new(),
                        body: Vec::new(),
                    });
                }
                Ok(Value::WindowObj)
            }
            NativeFnKind::Noop => Ok(Value::Undefined),
        }
    }

    fn get_prop(&self, obj: &Value, prop: &str, host: &JsHost<'_>) -> Value {
        match obj {
            Value::Object(o) => {
                let b = o.borrow();
                if let Some(v) = b.props.get(prop) {
                    return v.clone();
                }
                if let Some(p) = &b.proto {
                    return self.get_prop(&Value::Object(p.clone()), prop, host);
                }
                Value::Undefined
            }
            Value::Function(f) => f
                .props
                .borrow()
                .props
                .get(prop)
                .cloned()
                .unwrap_or(Value::Undefined),
            Value::Regex(pat, flags) => match prop {
                "source" => Value::String(pat.clone()),
                "flags" => Value::String(flags.clone()),
                "global" => Value::Bool(flags.contains('g')),
                "ignoreCase" => Value::Bool(flags.contains('i')),
                "multiline" => Value::Bool(flags.contains('m')),
                _ => Value::Undefined,
            },
            Value::Array(a) => match prop {
                "length" => Value::Number(a.borrow().len() as f64),
                _ => Value::Undefined,
            },
            Value::String(s) => match prop {
                "length" => Value::Number(s.chars().count() as f64),
                _ => Value::Undefined,
            },
            Value::MapObj(m) => match prop {
                "size" => Value::Number(m.borrow().len() as f64),
                _ => Value::Undefined,
            },
            Value::SetObj(s) => match prop {
                "size" => Value::Number(s.borrow().len() as f64),
                _ => Value::Undefined,
            },
            Value::ConsoleObj => match prop {
                "log" | "info" | "debug" => Value::NativeFn(NativeFnKind::ConsoleLog),
                "warn" => Value::NativeFn(NativeFnKind::ConsoleWarn),
                "error" => Value::NativeFn(NativeFnKind::ConsoleError),
                _ => Value::Undefined,
            },
            Value::MathObj => match prop {
                "PI" => Value::Number(std::f64::consts::PI),
                "E" => Value::Number(std::f64::consts::E),
                "LN2" => Value::Number(std::f64::consts::LN_2),
                "abs" => Value::NativeFn(NativeFnKind::MathMethod("abs")),
                "floor" => Value::NativeFn(NativeFnKind::MathMethod("floor")),
                "ceil" => Value::NativeFn(NativeFnKind::MathMethod("ceil")),
                "round" => Value::NativeFn(NativeFnKind::MathMethod("round")),
                "trunc" => Value::NativeFn(NativeFnKind::MathMethod("trunc")),
                "sqrt" => Value::NativeFn(NativeFnKind::MathMethod("sqrt")),
                "log" => Value::NativeFn(NativeFnKind::MathMethod("log")),
                "exp" => Value::NativeFn(NativeFnKind::MathMethod("exp")),
                "sin" => Value::NativeFn(NativeFnKind::MathMethod("sin")),
                "cos" => Value::NativeFn(NativeFnKind::MathMethod("cos")),
                "tan" => Value::NativeFn(NativeFnKind::MathMethod("tan")),
                "pow" => Value::NativeFn(NativeFnKind::MathMethod("pow")),
                "min" => Value::NativeFn(NativeFnKind::MathMethod("min")),
                "max" => Value::NativeFn(NativeFnKind::MathMethod("max")),
                "random" => Value::NativeFn(NativeFnKind::MathMethod("random")),
                _ => Value::Undefined,
            },
            Value::JsonObj => match prop {
                "parse" => Value::NativeFn(NativeFnKind::JsonParse),
                "stringify" => Value::NativeFn(NativeFnKind::JsonStringify),
                _ => Value::Undefined,
            },
            Value::WindowObj => match prop {
                "window" | "self" | "globalThis" | "top" | "parent" => Value::WindowObj,
                "document" => Value::DocumentObj,
                "location" => Value::LocationObj,
                "navigator" => Value::NavigatorObj,
                "history" => Value::HistoryObj,
                "localStorage" => Value::StorageObj(false),
                "sessionStorage" => Value::StorageObj(true),
                "console" => Value::ConsoleObj,
                "innerWidth" | "outerWidth" => Value::Number(self.vw as f64),
                "innerHeight" | "outerHeight" => Value::Number(self.vh as f64),
                "devicePixelRatio" => Value::Number(1.0),
                "scrollX" | "pageXOffset" => Value::Number(0.0),
                "scrollY" | "pageYOffset" => Value::Number(0.0),
                "screen" => {
                    let s = Rc::new(RefCell::new(JsObj::default()));
                    s.borrow_mut().props.insert("width".into(), Value::Number(self.vw as f64));
                    s.borrow_mut().props.insert("height".into(), Value::Number(self.vh as f64));
                    Value::Object(s)
                }
                _ => self.global.borrow().get(prop).unwrap_or(Value::Undefined),
            },
            Value::LocationObj => {
                let parts = split_url_parts(&host.url);
                match prop {
                    "href" => Value::String(host.url.clone()),
                    "protocol" => Value::String(parts.0),
                    "host" => Value::String(parts.1),
                    "hostname" => Value::String(parts.2),
                    "pathname" => Value::String(parts.3),
                    "search" => Value::String(parts.4),
                    "hash" => Value::String(parts.5),
                    "origin" => Value::String(parts.6),
                    _ => Value::Undefined,
                }
            }
            Value::NavigatorObj => match prop {
                "userAgent" => Value::String("Tiwut/0.1 (Unix; TiwutEngine)".into()),
                "platform" => Value::String("MacIntel".into()),
                "language" => Value::String("en-US".into()),
                "languages" => Value::Array(Rc::new(RefCell::new(vec![Value::String("en-US".into())]))),
                "cookieEnabled" => Value::Bool(true),
                "onLine" => Value::Bool(true),
                "getGamepads" => Value::NativeFn(NativeFnKind::EmptyArray),
                "clipboard" => {
                    let c = Rc::new(RefCell::new(JsObj::default()));
                    c.borrow_mut().props.insert("writeText".into(), Value::NativeFn(NativeFnKind::PromiseNoop));
                    Value::Object(c)
                }
                _ => Value::Undefined,
            },
            Value::HistoryObj => match prop {
                "length" => Value::Number(1.0),
                _ => Value::Undefined,
            },
            Value::DocumentObj => match prop {
                "body" => host.doc.body().map(Value::DomNode).unwrap_or(Value::Null),
                "head" => host.doc.head().map(Value::DomNode).unwrap_or(Value::Null),
                "documentElement" => host.doc.document_element().map(Value::DomNode).unwrap_or(Value::Null),
                "defaultView" => Value::WindowObj,
                "title" => Value::String(host.doc.title()),
                "URL" | "documentURI" => Value::String(host.url.clone()),
                "location" => Value::LocationObj,
                "cookie" => Value::String(host.cookies.clone()),
                "readyState" => Value::String("complete".into()),
                "hidden" => Value::Bool(false),
                "visibilityState" => Value::String("visible".into()),
                _ => Value::Undefined,
            },
            Value::ParsedDoc(doc) => {
                let d = doc.borrow();
                match prop {
                    "title" => Value::String(d.title()),
                    "body" => d.body().map(|id| Value::ParsedDomNode(doc.clone(), id)).unwrap_or(Value::Null),
                    "head" => d.head().map(|id| Value::ParsedDomNode(doc.clone(), id)).unwrap_or(Value::Null),
                    "documentElement" => d.document_element().map(|id| Value::ParsedDomNode(doc.clone(), id)).unwrap_or(Value::Null),
                    _ => Value::Undefined,
                }
            }
            Value::ParsedDomNode(doc, id) => {
                let d = doc.borrow();
                match prop {
                    "innerHTML" => Value::String(d.serialize_inner_html(*id)),
                    "outerHTML" => Value::String(d.serialize_outer_html(*id)),
                    "textContent" | "innerText" => Value::String(d.text_content(*id)),
                    "id" => Value::String(d.element(*id).and_then(|e| e.id.clone()).unwrap_or_default()),
                    "className" => Value::String(d.element(*id).map(|e| e.classes.join(" ")).unwrap_or_default()),
                    "tagName" | "nodeName" => d
                        .element(*id)
                        .map(|e| Value::String(e.tag.to_ascii_uppercase()))
                        .unwrap_or(Value::Undefined),
                    "attributes" => {
                        let attrs = d
                            .element(*id)
                            .map(|e| {
                                e.attrs
                                    .iter()
                                    .map(|(k, v)| {
                                        let a = Rc::new(RefCell::new(JsObj::default()));
                                        a.borrow_mut().props.insert("name".into(), Value::String(k.clone()));
                                        a.borrow_mut().props.insert("value".into(), Value::String(v.clone()));
                                        Value::Object(a)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Value::Array(Rc::new(RefCell::new(attrs)))
                    }
                    "href" | "src" => Value::String(
                        d.element(*id).and_then(|e| e.get_attr(prop)).unwrap_or("").to_string(),
                    ),
                    _ => Value::Undefined,
                }
            }
            Value::DomStyle(id) => {
                let target_css = if prop.starts_with("--") {
                    prop.to_string()
                } else {
                    camel_to_kebab(prop)
                };
                if let Some(style_str) = host.doc.element(*id).and_then(|e| e.get_attr("style")) {
                    for decl in style_str.split(';') {
                        if let Some((k, v)) = decl.split_once(':') {
                            if k.trim().eq_ignore_ascii_case(&target_css) {
                                return Value::String(v.trim().to_string());
                            }
                        }
                    }
                }
                Value::String(String::new())
            }
            Value::DomClassList(id) => match prop {
                "length" => Value::Number(
                    host.doc.element(*id).map(|e| e.classes.len() as f64).unwrap_or(0.0),
                ),
                "value" => Value::String(
                    host.doc.element(*id).map(|e| e.classes.join(" ")).unwrap_or_default(),
                ),
                _ => Value::Undefined,
            },
            Value::DomNode(id) => match prop {
                "tagName" | "nodeName" => host
                    .doc
                    .element(*id)
                    .map(|e| Value::String(e.tag.to_ascii_uppercase()))
                    .unwrap_or(Value::Undefined),
                "nodeType" => Value::Number(match &host.doc.get(*id).kind {
                    NodeKind::Element(e) if e.tag == "#fragment" => 11.0,
                    NodeKind::Element(_) => 1.0,
                    NodeKind::Text(_) => 3.0,
                    NodeKind::Comment(_) => 8.0,
                    NodeKind::Document => 9.0,
                }),
                "nodeValue" | "data" => match &host.doc.get(*id).kind {
                    NodeKind::Text(t) | NodeKind::Comment(t) => Value::String(t.clone()),
                    _ => Value::Null,
                },
                "id" => Value::String(
                    host.doc.element(*id).and_then(|e| e.id.clone()).unwrap_or_default(),
                ),
                "className" => Value::String(
                    host.doc.element(*id).map(|e| e.classes.join(" ")).unwrap_or_default(),
                ),
                "textContent" | "innerText" => Value::String(host.doc.text_content(*id)),
                "innerHTML" => Value::String(host.doc.serialize_inner_html(*id)),
                "outerHTML" => Value::String(host.doc.serialize_outer_html(*id)),
                "value" => Value::String(host.doc.input_value(*id)),
                "checked" => Value::Bool(host.doc.is_checked(*id)),
                "disabled" => Value::Bool(host.doc.element(*id).is_some_and(|e| e.get_attr("disabled").is_some())),
                "style" => Value::DomStyle(*id),
                "classList" => Value::DomClassList(*id),
                "clientHeight" | "offsetHeight" => Value::Number(self.vh as f64),
                "scrollHeight" => Value::Number((self.vh * 2.5) as f64),
                "clientWidth" | "offsetWidth" | "scrollWidth" => Value::Number(self.vw as f64),
                "scrollTop" | "scrollLeft" => Value::Number(0.0),
                "attributes" => {
                    let attrs = host
                        .doc
                        .element(*id)
                        .map(|e| {
                            e.attrs
                                .iter()
                                .map(|(k, v)| {
                                    let a = Rc::new(RefCell::new(JsObj::default()));
                                    a.borrow_mut().props.insert("name".into(), Value::String(k.clone()));
                                    a.borrow_mut().props.insert("value".into(), Value::String(v.clone()));
                                    Value::Object(a)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    Value::Array(Rc::new(RefCell::new(attrs)))
                }
                "dataset" => {
                    let o = Rc::new(RefCell::new(JsObj::default()));
                    if let Some(el) = host.doc.element(*id) {
                        for (k, v) in &el.attrs {
                            if let Some(rest) = k.strip_prefix("data-") {
                                o.borrow_mut().props.insert(kebab_to_camel(rest), Value::String(v.clone()));
                            }
                        }
                    }
                    Value::Object(o)
                }
                "parentNode" => host
                    .doc
                    .get(*id)
                    .parent
                    .filter(|p| host.doc.element(*p).is_some())
                    .map(Value::DomNode)
                    .unwrap_or(Value::Null),
                "parentElement" => host
                    .doc
                    .get(*id)
                    .parent
                    .filter(|p| host.doc.element(*p).is_some_and(|e| e.tag != "#fragment"))
                    .map(Value::DomNode)
                    .unwrap_or(Value::Null),
                "children" | "childNodes" => {
                    let ch = host
                        .doc
                        .children(*id)
                        .into_iter()
                        .filter(|c| prop == "childNodes" || host.doc.element(*c).is_some())
                        .map(Value::DomNode)
                        .collect();
                    Value::Array(Rc::new(RefCell::new(ch)))
                }
                "firstChild" | "firstElementChild" => host
                    .doc
                    .children(*id)
                    .into_iter()
                    .find(|c| prop == "firstChild" || host.doc.element(*c).is_some())
                    .map(Value::DomNode)
                    .unwrap_or(Value::Null),
                "lastElementChild" => host
                    .doc
                    .children(*id)
                    .into_iter()
                    .rev()
                    .find(|c| host.doc.element(*c).is_some())
                    .map(Value::DomNode)
                    .unwrap_or(Value::Null),
                "nextElementSibling" | "nextSibling" => {
                    let mut cur = host.doc.get(*id).next_sibling;
                    while let Some(s) = cur {
                        if prop == "nextSibling" || host.doc.element(s).is_some() {
                            return Value::DomNode(s);
                        }
                        cur = host.doc.get(s).next_sibling;
                    }
                    Value::Null
                }
                "previousElementSibling" | "previousSibling" => {
                    let mut cur = host.doc.get(*id).prev_sibling;
                    while let Some(s) = cur {
                        if prop == "previousSibling" || host.doc.element(s).is_some() {
                            return Value::DomNode(s);
                        }
                        cur = host.doc.get(s).prev_sibling;
                    }
                    Value::Null
                }
                "href" | "src" | "action" | "method" | "name" | "type" | "title" | "placeholder" => {
                    Value::String(
                        host.doc
                            .element(*id)
                            .and_then(|e| e.get_attr(prop))
                            .unwrap_or("")
                            .to_string(),
                    )
                }
                "form" => find_form_for_element(host.doc, *id)
                    .map(Value::DomNode)
                    .unwrap_or(Value::Null),
                _ => Value::Undefined,
            },
            _ => Value::Undefined,
        }
    }

    fn set_prop(&mut self, obj: &Value, prop: &str, val: Value, host: &mut JsHost<'_>) {
        match obj {
            Value::Object(o) => {
                o.borrow_mut().props.insert(prop.to_string(), val);
            }
            Value::Function(f) => {
                f.props.borrow_mut().props.insert(prop.to_string(), val);
            }
            Value::WindowObj => {
                if prop == "location" {
                    let next = val.to_js_string();
                    if !next.is_empty() {
                        host.pending_navigations.push(PendingNav {
                            url: next,
                            method: "GET".into(),
                            content_type: String::new(),
                            body: Vec::new(),
                        });
                    }
                } else {
                    self.global.borrow_mut().vars.insert(prop.to_string(), (val, false));
                }
            }
            Value::LocationObj => {
                if prop == "href" {
                    let next = val.to_js_string();
                    if !next.is_empty() {
                        host.pending_navigations.push(PendingNav {
                            url: next,
                            method: "GET".into(),
                            content_type: String::new(),
                            body: Vec::new(),
                        });
                    }
                }
            }
            Value::DocumentObj => match prop {
                "title" => {
                    if let Some(t) = host.doc.find_by_tag("title").into_iter().next() {
                        host.doc.set_text_content(t, &val.to_js_string());
                    }
                }
                "location" => {
                    let next = val.to_js_string();
                    if !next.is_empty() {
                        host.pending_navigations.push(PendingNav {
                            url: next,
                            method: "GET".into(),
                            content_type: String::new(),
                            body: Vec::new(),
                        });
                    }
                }
                "cookie" => {
                    let c = val.to_js_string();
                    let nv = c.split(';').next().unwrap_or("").trim();
                    if !nv.is_empty() {
                        if host.cookies.is_empty() {
                            host.cookies = nv.to_string();
                        } else {
                            host.cookies.push_str("; ");
                            host.cookies.push_str(nv);
                        }
                    }
                }
                _ => {}
            },
            Value::DomNode(id) => match prop {
                "textContent" | "innerText" | "nodeValue" | "data" => {
                    host.doc.set_text_content(*id, &val.to_js_string());
                    host.dom_dirty = true;
                }
                "innerHTML" => {
                    for c in host.doc.children(*id) {
                        host.doc.detach(c);
                    }
                    let (frag, roots) = parse_fragment(&val.to_js_string());
                    for r in roots {
                        let copied = copy_subtree(&frag, r, host.doc);
                        host.doc.append_child(*id, copied);
                    }
                    host.dom_dirty = true;
                }
                "id" => {
                    if let Some(el) = host.doc.element_mut(*id) {
                        el.set_attr("id", &val.to_js_string());
                        host.dom_dirty = true;
                    }
                }
                "className" => {
                    if let Some(el) = host.doc.element_mut(*id) {
                        el.set_attr("class", &val.to_js_string());
                        host.dom_dirty = true;
                    }
                }
                "value" => {
                    host.doc.input_values.insert(*id, val.to_js_string());
                    host.dom_dirty = true;
                }
                "checked" => {
                    host.doc.checked_nodes.insert(*id, val.is_truthy());
                    host.dom_dirty = true;
                }
                "disabled" => {
                    if let Some(el) = host.doc.element_mut(*id) {
                        if val.is_truthy() {
                            el.set_attr("disabled", "");
                        } else {
                            el.remove_attr("disabled");
                        }
                        host.dom_dirty = true;
                    }
                }
                _ => {
                    if let Some(el) = host.doc.element_mut(*id) {
                        el.set_attr(prop, &val.to_js_string());
                        host.dom_dirty = true;
                    }
                }
            },
            Value::DomStyle(id) => {
                let css_prop = if prop.starts_with("--") {
                    prop.to_string()
                } else {
                    camel_to_kebab(prop)
                };
                let css_val = val.to_js_string();
                set_inline_style_prop(host, *id, &css_prop, &css_val);
            }
            _ => {}
        }
    }

    fn get_index(&self, obj: &Value, idx: &Value, host: &JsHost<'_>) -> Value {
        match obj {
            Value::Array(arr) => {
                let i = idx.to_number() as isize;
                let a = arr.borrow();
                if i >= 0 && (i as usize) < a.len() {
                    a[i as usize].clone()
                } else {
                    Value::Undefined
                }
            }
            Value::String(s) => {
                let i = idx.to_number() as isize;
                if i >= 0 {
                    s.chars().nth(i as usize).map(|c| Value::String(c.to_string())).unwrap_or(Value::Undefined)
                } else {
                    Value::Undefined
                }
            }
            _ => self.get_prop(obj, &idx.to_js_string(), host),
        }
    }

    fn set_index(&mut self, obj: &Value, idx: &Value, val: Value, host: &mut JsHost<'_>) {
        if let Value::Array(arr) = obj {
            let i = idx.to_number() as isize;
            if i >= 0 {
                let ui = i as usize;
                let mut a = arr.borrow_mut();
                if ui >= a.len() && ui < 100_000 {
                    a.resize(ui + 1, Value::Undefined);
                }
                if ui < a.len() {
                    a[ui] = val;
                }
                return;
            }
        }
        self.set_prop(obj, &idx.to_js_string(), val, host);
    }

    fn call_method(
        &mut self,
        obj: &Value,
        method: &str,
        args: &[Value],
        fuel: &mut usize,
        depth: usize,
        host: &mut JsHost<'_>,
    ) -> Result<Value, String> {
        match obj {
            Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _) => match method {
                "call" => {
                    let this_arg = args.first().cloned().unwrap_or(Value::WindowObj);
                    self.call_value(obj.clone(), this_arg, args.get(1..).unwrap_or(&[]), fuel, depth, host)
                }
                "apply" => {
                    let this_arg = args.first().cloned().unwrap_or(Value::WindowObj);
                    let arr = match args.get(1) {
                        Some(Value::Array(a)) => a.borrow().clone(),
                        _ => Vec::new(),
                    };
                    self.call_value(obj.clone(), this_arg, &arr, fuel, depth, host)
                }
                "bind" => {
                    let this_arg = args.first().cloned().unwrap_or(Value::WindowObj);
                    let b_args = args.get(1..).unwrap_or(&[]).to_vec();
                    Ok(Value::BoundFn(Box::new(obj.clone()), Box::new(this_arg), b_args))
                }
                _ => Ok(Value::Undefined),
            },
            Value::Regex(pat, flags) => match method {
                "test" => {
                    let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Bool(regex_test(pat, flags, &s)))
                }
                "exec" => {
                    let s = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    if let Some(m) = regex_exec(pat, flags, &s, 0) {
                        let mut res = vec![Value::String(m.matched)];
                        for g in m.groups {
                            res.push(g.map(Value::String).unwrap_or(Value::Undefined));
                        }
                        Ok(Value::Array(Rc::new(RefCell::new(res))))
                    } else {
                        Ok(Value::Null)
                    }
                }
                "toString" => Ok(Value::String(format!("/{pat}/{flags}"))),
                _ => Ok(Value::Undefined),
            },
            Value::LocationObj => match method {
                "assign" | "replace" => {
                    let u = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    if !u.is_empty() {
                        host.pending_navigations.push(PendingNav {
                            url: u,
                            method: "GET".into(),
                            content_type: String::new(),
                            body: Vec::new(),
                        });
                    }
                    Ok(Value::Undefined)
                }
                "reload" => {
                    host.pending_navigations.push(PendingNav {
                        url: host.url.clone(),
                        method: "GET".into(),
                        content_type: String::new(),
                        body: Vec::new(),
                    });
                    Ok(Value::Undefined)
                }
                "toString" => Ok(Value::String(host.url.clone())),
                _ => Ok(Value::Undefined),
            },
            Value::StorageObj(is_session) => {
                let store = if *is_session {
                    &mut self.session_storage
                } else {
                    &mut self.local_storage
                };
                match method {
                    "getItem" => {
                        let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        Ok(store.get(&k).cloned().map(Value::String).unwrap_or(Value::Null))
                    }
                    "setItem" => {
                        let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        let v = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                        store.insert(k, v);
                        Ok(Value::Undefined)
                    }
                    "removeItem" => {
                        let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        store.remove(&k);
                        Ok(Value::Undefined)
                    }
                    "clear" => {
                        store.clear();
                        Ok(Value::Undefined)
                    }
                    _ => Ok(Value::Undefined),
                }
            }
            Value::MapObj(m) => match method {
                "get" => {
                    let k = args.first().cloned().unwrap_or(Value::Undefined);
                    Ok(m.borrow().iter().find(|(ek, _)| strict_eq(ek, &k)).map(|(_, v)| v.clone()).unwrap_or(Value::Undefined))
                }
                "set" => {
                    let k = args.first().cloned().unwrap_or(Value::Undefined);
                    let v = args.get(1).cloned().unwrap_or(Value::Undefined);
                    let mut mb = m.borrow_mut();
                    if let Some(pair) = mb.iter_mut().find(|(ek, _)| strict_eq(ek, &k)) {
                        pair.1 = v;
                    } else {
                        mb.push((k, v));
                    }
                    drop(mb);
                    Ok(obj.clone())
                }
                "has" => {
                    let k = args.first().cloned().unwrap_or(Value::Undefined);
                    Ok(Value::Bool(m.borrow().iter().any(|(ek, _)| strict_eq(ek, &k))))
                }
                "delete" => {
                    let k = args.first().cloned().unwrap_or(Value::Undefined);
                    let before = m.borrow().len();
                    m.borrow_mut().retain(|(ek, _)| !strict_eq(ek, &k));
                    Ok(Value::Bool(m.borrow().len() < before))
                }
                "clear" => {
                    m.borrow_mut().clear();
                    Ok(Value::Undefined)
                }
                "toString" => {
                    let pairs: Vec<String> = m
                        .borrow()
                        .iter()
                        .map(|(k, v)| format!("{}={}", percent_encode_js(&k.to_js_string(), false), percent_encode_js(&v.to_js_string(), false)))
                        .collect();
                    Ok(Value::String(pairs.join("&")))
                }
                _ => Ok(Value::Undefined),
            },
            Value::SetObj(s) => match method {
                "add" => {
                    let k = args.first().cloned().unwrap_or(Value::Undefined);
                    if !s.borrow().iter().any(|x| strict_eq(x, &k)) {
                        s.borrow_mut().push(k);
                    }
                    Ok(obj.clone())
                }
                "has" => {
                    let k = args.first().cloned().unwrap_or(Value::Undefined);
                    Ok(Value::Bool(s.borrow().iter().any(|x| strict_eq(x, &k))))
                }
                "delete" => {
                    let k = args.first().cloned().unwrap_or(Value::Undefined);
                    let before = s.borrow().len();
                    s.borrow_mut().retain(|x| !strict_eq(x, &k));
                    Ok(Value::Bool(s.borrow().len() < before))
                }
                "clear" => {
                    s.borrow_mut().clear();
                    Ok(Value::Undefined)
                }
                _ => Ok(Value::Undefined),
            },
            Value::Array(arr) => match method {
                "push" => {
                    let mut a = arr.borrow_mut();
                    for x in args {
                        a.push(x.clone());
                    }
                    Ok(Value::Number(a.len() as f64))
                }
                "pop" => Ok(arr.borrow_mut().pop().unwrap_or(Value::Undefined)),
                "shift" => {
                    let mut a = arr.borrow_mut();
                    Ok(if a.is_empty() { Value::Undefined } else { a.remove(0) })
                }
                "unshift" => {
                    let mut a = arr.borrow_mut();
                    for (i, x) in args.iter().enumerate() {
                        a.insert(i, x.clone());
                    }
                    Ok(Value::Number(a.len() as f64))
                }
                "concat" => {
                    let mut out = arr.borrow().clone();
                    for arg in args {
                        if let Value::Array(other) = arg {
                            out.extend(other.borrow().iter().cloned());
                        } else {
                            out.push(arg.clone());
                        }
                    }
                    Ok(Value::Array(Rc::new(RefCell::new(out))))
                }
                "splice" => {
                    let mut a = arr.borrow_mut();
                    let len = a.len() as isize;
                    let s = norm_slice_idx(args.first().map(|v| v.to_number() as isize).unwrap_or(0), len);
                    let del = args.get(1).map(|v| (v.to_number().max(0.0) as usize).min(a.len() - s)).unwrap_or(a.len() - s);
                    let removed: Vec<Value> = a.drain(s..s + del).collect();
                    for (off, item) in args.iter().skip(2).enumerate() {
                        a.insert(s + off, item.clone());
                    }
                    Ok(Value::Array(Rc::new(RefCell::new(removed))))
                }
                "flat" => {
                    let mut out = Vec::new();
                    for x in arr.borrow().iter() {
                        if let Value::Array(sub) = x {
                            out.extend(sub.borrow().iter().cloned());
                        } else {
                            out.push(x.clone());
                        }
                    }
                    Ok(Value::Array(Rc::new(RefCell::new(out))))
                }
                "fill" => {
                    let v = args.first().cloned().unwrap_or(Value::Undefined);
                    for x in arr.borrow_mut().iter_mut() {
                        *x = v.clone();
                    }
                    Ok(obj.clone())
                }
                "sort" => {
                    let mut items = arr.borrow().clone();
                    if let Some(cmp_fn) = args.first().filter(|v| !matches!(v, Value::Undefined | Value::Null)) {
                        for i in 1..items.len() {
                            let mut j = i;
                            while j > 0 {
                                let ord = self.call_value(
                                    cmp_fn.clone(),
                                    Value::Undefined,
                                    &[items[j - 1].clone(), items[j].clone()],
                                    fuel,
                                    depth + 1,
                                    host,
                                )?;
                                if ord.to_number() > 0.0 {
                                    items.swap(j - 1, j);
                                    j -= 1;
                                } else {
                                    break;
                                }
                            }
                        }
                    } else {
                        items.sort_by(|a, b| a.to_js_string().cmp(&b.to_js_string()));
                    }
                    *arr.borrow_mut() = items;
                    Ok(obj.clone())
                }
                "at" => {
                    let a = arr.borrow();
                    let len = a.len() as isize;
                    let raw = args.first().map(|v| v.to_number() as isize).unwrap_or(0);
                    let idx = if raw < 0 { len + raw } else { raw };
                    Ok(if idx >= 0 && (idx as usize) < a.len() { a[idx as usize].clone() } else { Value::Undefined })
                }
                "flatMap" => {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let items = arr.borrow().clone();
                    let mut out = Vec::new();
                    for (idx, it) in items.into_iter().enumerate() {
                        let r = self.call_value(
                            cb.clone(),
                            Value::Undefined,
                            &[it, Value::Number(idx as f64), Value::Array(arr.clone())],
                            fuel,
                            depth + 1,
                            host,
                        )?;
                        if let Value::Array(sub) = r {
                            out.extend(sub.borrow().iter().cloned());
                        } else {
                            out.push(r);
                        }
                    }
                    Ok(Value::Array(Rc::new(RefCell::new(out))))
                }
                "join" => {
                    let sep = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| ",".into());
                    let s = arr.borrow().iter().map(|v| v.to_js_string()).collect::<Vec<_>>().join(&sep);
                    Ok(Value::String(s))
                }
                "includes" => {
                    let target = args.first().cloned().unwrap_or(Value::Undefined);
                    Ok(Value::Bool(arr.borrow().iter().any(|v| strict_eq(v, &target))))
                }
                "indexOf" => {
                    let target = args.first().cloned().unwrap_or(Value::Undefined);
                    let pos = arr.borrow().iter().position(|v| strict_eq(v, &target));
                    Ok(Value::Number(pos.map(|i| i as f64).unwrap_or(-1.0)))
                }
                "slice" => {
                    let a = arr.borrow();
                    let len = a.len() as isize;
                    let s = norm_slice_idx(args.first().map(|v| v.to_number() as isize).unwrap_or(0), len);
                    let e = norm_slice_idx(args.get(1).map(|v| v.to_number() as isize).unwrap_or(len), len);
                    let slice = if s < e { a[s..e].to_vec() } else { Vec::new() };
                    Ok(Value::Array(Rc::new(RefCell::new(slice))))
                }
                "reverse" => {
                    arr.borrow_mut().reverse();
                    Ok(Value::Array(arr.clone()))
                }
                "forEach" | "map" | "filter" | "find" | "findIndex" | "some" | "every" => {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let items = arr.borrow().clone();
                    let mut out = Vec::new();
                    for (idx, it) in items.into_iter().enumerate() {
                        let r = self.call_value(
                            cb.clone(),
                            Value::Undefined,
                            &[it.clone(), Value::Number(idx as f64), Value::Array(arr.clone())],
                            fuel,
                            depth + 1,
                            host,
                        )?;
                        match method {
                            "map" => out.push(r),
                            "filter" if r.is_truthy() => out.push(it),
                            "find" if r.is_truthy() => return Ok(it),
                            "findIndex" if r.is_truthy() => return Ok(Value::Number(idx as f64)),
                            "some" if r.is_truthy() => return Ok(Value::Bool(true)),
                            "every" if !r.is_truthy() => return Ok(Value::Bool(false)),
                            _ => {}
                        }
                    }
                    Ok(match method {
                        "forEach" | "find" => Value::Undefined,
                        "findIndex" => Value::Number(-1.0),
                        "some" => Value::Bool(false),
                        "every" => Value::Bool(true),
                        _ => Value::Array(Rc::new(RefCell::new(out))),
                    })
                }
                "reduce" => {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let items = arr.borrow().clone();
                    let mut start = 0usize;
                    let mut acc = if let Some(init) = args.get(1) {
                        init.clone()
                    } else if !items.is_empty() {
                        start = 1;
                        items[0].clone()
                    } else {
                        return Err("Reduce of empty array with no initial value".into());
                    };
                    for i in start..items.len() {
                        acc = self.call_value(
                            cb.clone(),
                            Value::Undefined,
                            &[acc, items[i].clone(), Value::Number(i as f64)],
                            fuel,
                            depth + 1,
                            host,
                        )?;
                    }
                    Ok(acc)
                }
                _ => Ok(Value::Undefined),
            },
            Value::String(s) => match method {
                "trim" => Ok(Value::String(s.trim().to_string())),
                "trimStart" | "trimLeft" => Ok(Value::String(s.trim_start().to_string())),
                "trimEnd" | "trimRight" => Ok(Value::String(s.trim_end().to_string())),
                "toLowerCase" | "toLocaleLowerCase" => Ok(Value::String(s.to_lowercase())),
                "toUpperCase" | "toLocaleUpperCase" => Ok(Value::String(s.to_uppercase())),
                "includes" => {
                    let needle = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Bool(s.contains(&needle)))
                }
                "startsWith" => {
                    let needle = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Bool(s.starts_with(&needle)))
                }
                "endsWith" => {
                    let needle = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Bool(s.ends_with(&needle)))
                }
                "indexOf" => {
                    let needle = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Number(s.find(&needle).map(|i| i as f64).unwrap_or(-1.0)))
                }
                "lastIndexOf" => {
                    let needle = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Number(s.rfind(&needle).map(|i| i as f64).unwrap_or(-1.0)))
                }
                "search" => {
                    if let Some(Value::Regex(pat, flags)) = args.first() {
                        Ok(Value::Number(regex_exec(pat, flags, s, 0).map(|m| m.start as f64).unwrap_or(-1.0)))
                    } else {
                        let needle = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        Ok(Value::Number(s.find(&needle).map(|i| i as f64).unwrap_or(-1.0)))
                    }
                }
                "match" => {
                    if let Some(Value::Regex(pat, flags)) = args.first() {
                        let hits = regex_find_all(pat, flags, s);
                        if hits.is_empty() {
                            Ok(Value::Null)
                        } else if flags.contains('g') {
                            Ok(Value::Array(Rc::new(RefCell::new(
                                hits.into_iter().map(|m| Value::String(m.matched)).collect(),
                            ))))
                        } else {
                            let m = &hits[0];
                            let mut out = vec![Value::String(m.matched.clone())];
                            for g in &m.groups {
                                out.push(g.clone().map(Value::String).unwrap_or(Value::Undefined));
                            }
                            Ok(Value::Array(Rc::new(RefCell::new(out))))
                        }
                    } else {
                        Ok(Value::Null)
                    }
                }
                "split" => {
                    if let Some(Value::Regex(pat, flags)) = args.first() {
                        let hits = regex_find_all(pat, &format!("g{flags}"), s);
                        let chars: Vec<char> = s.chars().collect();
                        let mut parts = Vec::new();
                        let mut prev = 0usize;
                        for m in hits {
                            parts.push(Value::String(chars[prev..m.start].iter().collect()));
                            for g in m.groups {
                                parts.push(g.map(Value::String).unwrap_or(Value::Undefined));
                            }
                            prev = m.end;
                        }
                        parts.push(Value::String(chars[prev..].iter().collect()));
                        Ok(Value::Array(Rc::new(RefCell::new(parts))))
                    } else {
                        let sep = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        let parts = if sep.is_empty() {
                            s.chars().map(|c| Value::String(c.to_string())).collect()
                        } else {
                            s.split(&sep).map(|p| Value::String(p.to_string())).collect()
                        };
                        Ok(Value::Array(Rc::new(RefCell::new(parts))))
                    }
                }
                "replace" | "replaceAll" => {
                    if let Some(Value::Regex(pat, flags)) = args.first() {
                        let effective_flags = if method == "replaceAll" && !flags.contains('g') {
                            format!("g{flags}")
                        } else {
                            flags.clone()
                        };
                        let hits = regex_find_all(pat, &effective_flags, s);
                        let chars: Vec<char> = s.chars().collect();
                        let mut out = String::new();
                        let mut prev = 0usize;
                        for m in hits {
                            out.push_str(&chars[prev..m.start].iter().collect::<String>());
                            let rep_val = args.get(1).cloned().unwrap_or(Value::Undefined);
                            let rep = match rep_val {
                                Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _) => {
                                    let mut cb_args = vec![Value::String(m.matched.clone())];
                                    for g in &m.groups {
                                        cb_args.push(g.clone().map(Value::String).unwrap_or(Value::Undefined));
                                    }
                                    cb_args.push(Value::Number(m.start as f64));
                                    cb_args.push(Value::String(s.clone()));
                                    self.call_value(rep_val, Value::Undefined, &cb_args, fuel, depth + 1, host)?
                                        .to_js_string()
                                }
                                other => {
                                    let before: String = chars[..m.start].iter().collect();
                                    let after: String = chars[m.end..].iter().collect();
                                    expand_replacement(&other.to_js_string(), &m.matched, &m.groups, &before, &after)
                                }
                            };
                            out.push_str(&rep);
                            prev = m.end;
                        }
                        out.push_str(&chars[prev..].iter().collect::<String>());
                        Ok(Value::String(out))
                    } else {
                        let pat = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                        let rep = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                        if method == "replaceAll" {
                            Ok(Value::String(s.replace(&pat, &rep)))
                        } else {
                            Ok(Value::String(s.replacen(&pat, &rep, 1)))
                        }
                    }
                }
                "slice" | "substring" => {
                    let chars: Vec<char> = s.chars().collect();
                    let len = chars.len() as isize;
                    let a = norm_slice_idx(args.first().map(|v| v.to_number() as isize).unwrap_or(0), len);
                    let b = norm_slice_idx(args.get(1).map(|v| v.to_number() as isize).unwrap_or(len), len);
                    let sub: String = if a < b { chars[a..b].iter().collect() } else { String::new() };
                    Ok(Value::String(sub))
                }
                "charAt" => {
                    let i = args.first().map(|v| v.to_number() as usize).unwrap_or(0);
                    Ok(Value::String(s.chars().nth(i).map(|c| c.to_string()).unwrap_or_default()))
                }
                "charCodeAt" => {
                    let i = args.first().map(|v| v.to_number() as usize).unwrap_or(0);
                    Ok(Value::Number(s.chars().nth(i).map(|c| c as u32 as f64).unwrap_or(f64::NAN)))
                }
                "repeat" => {
                    let n = args.first().map(|v| v.to_number().clamp(0.0, 10_000.0) as usize).unwrap_or(0);
                    Ok(Value::String(s.repeat(n)))
                }
                _ => Ok(Value::Undefined),
            },
            Value::WindowObj => match method {
                "open" => self.call_native(NativeFnKind::WindowOpen, obj, args, fuel, depth, host),
                "scrollTo" | "scroll" | "scrollBy" => Ok(Value::Undefined),
                "addEventListener" => {
                    let ev = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    self.doc_listeners.entry(ev).or_default().push(cb);
                    Ok(Value::Undefined)
                }
                "matchMedia" => {
                    let q = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let ql = q.to_ascii_lowercase();
                    let matches = if ql.contains("prefers-color-scheme: dark") {
                        self.dark_mode
                    } else if ql.contains("prefers-color-scheme: light") {
                        !self.dark_mode
                    } else {
                        false
                    };
                    let o = Rc::new(RefCell::new(JsObj::default()));
                    let mut om = o.borrow_mut();
                    om.props.insert("matches".into(), Value::Bool(matches));
                    om.props.insert("media".into(), Value::String(q));
                    om.props.insert("addListener".into(), Value::NativeFn(NativeFnKind::Noop));
                    om.props.insert("addEventListener".into(), Value::NativeFn(NativeFnKind::Noop));
                    om.props.insert("removeListener".into(), Value::NativeFn(NativeFnKind::Noop));
                    drop(om);
                    Ok(Value::Object(o))
                }
                "getComputedStyle" => {
                    if let Some(Value::DomNode(id)) = args.first() {
                        Ok(Value::DomStyle(*id))
                    } else {
                        Ok(Value::Object(Rc::new(RefCell::new(JsObj::default()))))
                    }
                }
                _ => {
                    let fn_val = self.get_prop(obj, method, host);
                    self.call_value(fn_val, obj.clone(), args, fuel, depth, host)
                }
            },
            Value::HistoryObj => match method {
                "pushState" | "replaceState" | "back" | "forward" | "go" => Ok(Value::Undefined),
                _ => Ok(Value::Undefined),
            },
            Value::NavigatorObj => match method {
                "getGamepads" => Ok(Value::Array(Rc::new(RefCell::new(Vec::new())))),
                _ => Ok(Value::Undefined),
            },
            Value::DocumentObj => match method {
                "getElementById" => {
                    let id = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(host.doc.find_by_id(&id).map(Value::DomNode).unwrap_or(Value::Null))
                }
                "querySelector" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let found = (0..host.doc.nodes.len())
                        .map(NodeId)
                        .find(|&nid| matches_selector_str(host.doc, nid, &sel));
                    Ok(found.map(Value::DomNode).unwrap_or(Value::Null))
                }
                "querySelectorAll" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let found: Vec<Value> = (0..host.doc.nodes.len())
                        .map(NodeId)
                        .filter(|&nid| matches_selector_str(host.doc, nid, &sel))
                        .map(Value::DomNode)
                        .collect();
                    Ok(Value::Array(Rc::new(RefCell::new(found))))
                }
                "getElementsByTagName" => {
                    let tag = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let nodes = host.doc.find_by_tag(&tag).into_iter().map(Value::DomNode).collect();
                    Ok(Value::Array(Rc::new(RefCell::new(nodes))))
                }
                "getElementsByClassName" => {
                    let cls = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let nodes = (0..host.doc.nodes.len())
                        .map(NodeId)
                        .filter(|&nid| host.doc.element(nid).is_some_and(|e| e.has_class(&cls)))
                        .map(Value::DomNode)
                        .collect();
                    Ok(Value::Array(Rc::new(RefCell::new(nodes))))
                }
                "createElement" => {
                    let tag = args.first().map(|v| v.to_js_string()).unwrap_or_else(|| "div".into());
                    let id = host.doc.create_element(&tag, Vec::new());
                    Ok(Value::DomNode(id))
                }
                "createDocumentFragment" => {
                    let id = host.doc.create_element("#fragment", Vec::new());
                    Ok(Value::DomNode(id))
                }
                "createTextNode" => {
                    let txt = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let id = host.doc.create_text(txt);
                    Ok(Value::DomNode(id))
                }
                "createTreeWalker" => {
                    let root = match args.first() {
                        Some(Value::DomNode(id)) => *id,
                        _ => host.doc.document_element().unwrap_or(host.doc.root),
                    };
                    let what_to_show = args.get(1).map(|v| v.to_number() as i64).unwrap_or(-1) as u32;
                    let filter = args.get(2).cloned().unwrap_or(Value::Undefined);
                    let nodes = self.collect_tree_walker(root, what_to_show, &filter, fuel, depth + 1, host)?;
                    Ok(Value::TreeWalkerObj(Rc::new(RefCell::new(TreeWalkerState {
                        nodes,
                        idx: 0,
                    }))))
                }
                "addEventListener" => {
                    let ev = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    self.doc_listeners.entry(ev).or_default().push(cb);
                    Ok(Value::Undefined)
                }
                _ => Ok(Value::Undefined),
            },
            Value::TreeWalkerObj(state) => match method {
                "nextNode" => {
                    let mut st = state.borrow_mut();
                    if st.idx < st.nodes.len() {
                        let nid = st.nodes[st.idx];
                        st.idx += 1;
                        Ok(Value::DomNode(nid))
                    } else {
                        Ok(Value::Null)
                    }
                }
                _ => Ok(Value::Undefined),
            },
            Value::IntersectionObserverObj(state) => match method {
                "observe" => {
                    if let Some(target) = args.first() {
                        let mut st = state.borrow_mut();
                        st.pending_targets.push(target.clone());
                        if !st.scheduled {
                            st.scheduled = true;
                            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
                            let tid = self.next_timer_id;
                            self.next_timer_id += 1;
                            self.timers.push(PendingTimer {
                                id: tid,
                                fire_at_ms: now,
                                interval_ms: None,
                                callback: obj.clone(),
                            });
                        }
                    }
                    Ok(Value::Undefined)
                }
                "unobserve" | "disconnect" => {
                    state.borrow_mut().pending_targets.clear();
                    Ok(Value::Undefined)
                }
                "takeRecords" => Ok(Value::Array(Rc::new(RefCell::new(Vec::new())))),
                _ => Ok(Value::Undefined),
            },
            Value::ParsedDoc(doc) => match method {
                "getElementById" => {
                    let id = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(doc.borrow().find_by_id(&id).map(|nid| Value::ParsedDomNode(doc.clone(), nid)).unwrap_or(Value::Null))
                }
                "querySelector" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let d = doc.borrow();
                    let found = (0..d.nodes.len()).map(NodeId).find(|&nid| matches_selector_str(&d, nid, &sel));
                    Ok(found.map(|nid| Value::ParsedDomNode(doc.clone(), nid)).unwrap_or(Value::Null))
                }
                "querySelectorAll" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let d = doc.borrow();
                    let found: Vec<Value> = (0..d.nodes.len())
                        .map(NodeId)
                        .filter(|&nid| matches_selector_str(&d, nid, &sel))
                        .map(|nid| Value::ParsedDomNode(doc.clone(), nid))
                        .collect();
                    Ok(Value::Array(Rc::new(RefCell::new(found))))
                }
                "getElementsByTagName" => {
                    let tag = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let nodes = doc.borrow().find_by_tag(&tag).into_iter().map(|nid| Value::ParsedDomNode(doc.clone(), nid)).collect();
                    Ok(Value::Array(Rc::new(RefCell::new(nodes))))
                }
                "getElementsByClassName" => {
                    let cls = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let d = doc.borrow();
                    let nodes = (0..d.nodes.len())
                        .map(NodeId)
                        .filter(|&nid| d.element(nid).is_some_and(|e| e.has_class(&cls)))
                        .map(|nid| Value::ParsedDomNode(doc.clone(), nid))
                        .collect();
                    Ok(Value::Array(Rc::new(RefCell::new(nodes))))
                }
                _ => Ok(Value::Undefined),
            },
            Value::ParsedDomNode(doc, id) => match method {
                "getAttribute" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(doc.borrow().element(*id).and_then(|e| e.get_attr(&k)).map(|v| Value::String(v.to_string())).unwrap_or(Value::Null))
                }
                "querySelector" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let d = doc.borrow();
                    let found = collect_descendants(&d, *id).into_iter().find(|&nid| matches_selector_str(&d, nid, &sel));
                    Ok(found.map(|nid| Value::ParsedDomNode(doc.clone(), nid)).unwrap_or(Value::Null))
                }
                "querySelectorAll" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let d = doc.borrow();
                    let found = collect_descendants(&d, *id)
                        .into_iter()
                        .filter(|&nid| matches_selector_str(&d, nid, &sel))
                        .map(|nid| Value::ParsedDomNode(doc.clone(), nid))
                        .collect();
                    Ok(Value::Array(Rc::new(RefCell::new(found))))
                }
                _ => Ok(Value::Undefined),
            },
            Value::DomStyle(id) => match method {
                "setProperty" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let v = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                    let css_prop = if k.starts_with("--") { k } else { camel_to_kebab(&k) };
                    set_inline_style_prop(host, *id, &css_prop, &v);
                    Ok(Value::Undefined)
                }
                "getPropertyValue" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let css_prop = if k.starts_with("--") { k } else { camel_to_kebab(&k) };
                    Ok(self.get_prop(obj, &css_prop, host))
                }
                "removeProperty" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let css_prop = if k.starts_with("--") { k } else { camel_to_kebab(&k) };
                    set_inline_style_prop(host, *id, &css_prop, "");
                    Ok(Value::String(String::new()))
                }
                _ => Ok(Value::Undefined),
            },
            Value::DomNode(id) => match method {
                "getAttribute" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(host
                        .doc
                        .element(*id)
                        .and_then(|e| e.get_attr(&k))
                        .map(|v| Value::String(v.to_string()))
                        .unwrap_or(Value::Null))
                }
                "hasAttribute" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Bool(host.doc.element(*id).is_some_and(|e| e.get_attr(&k).is_some())))
                }
                "setAttribute" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let v = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                    if let Some(el) = host.doc.element_mut(*id) {
                        el.set_attr(&k, &v);
                        host.dom_dirty = true;
                    }
                    Ok(Value::Undefined)
                }
                "removeAttribute" => {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    if let Some(el) = host.doc.element_mut(*id) {
                        el.remove_attr(&k);
                        host.dom_dirty = true;
                    }
                    Ok(Value::Undefined)
                }
                "appendChild" => {
                    if let Some(Value::DomNode(child)) = args.first() {
                        insert_node_or_fragment(host.doc, *id, *child, None);
                        host.dom_dirty = true;
                        Ok(Value::DomNode(*child))
                    } else {
                        Ok(Value::Undefined)
                    }
                }
                "removeChild" => {
                    if let Some(Value::DomNode(child)) = args.first() {
                        host.doc.detach(*child);
                        host.dom_dirty = true;
                        Ok(Value::DomNode(*child))
                    } else {
                        Ok(Value::Undefined)
                    }
                }
                "insertBefore" => {
                    if let (Some(Value::DomNode(nc)), Some(ref_val)) = (args.first(), args.get(1)) {
                        let ref_opt = match ref_val {
                            Value::DomNode(rc) => Some(*rc),
                            _ => None,
                        };
                        insert_node_or_fragment(host.doc, *id, *nc, ref_opt);
                        host.dom_dirty = true;
                        Ok(Value::DomNode(*nc))
                    } else {
                        Ok(Value::Undefined)
                    }
                }
                "replaceChild" => {
                    if let (Some(Value::DomNode(nc)), Some(Value::DomNode(oc))) = (args.first(), args.get(1)) {
                        insert_node_or_fragment(host.doc, *id, *nc, Some(*oc));
                        host.doc.detach(*oc);
                        host.dom_dirty = true;
                        Ok(Value::DomNode(*oc))
                    } else {
                        Ok(Value::Undefined)
                    }
                }
                "getContext" => {
                    let kind = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    if kind == "2d" {
                        Ok(make_canvas_2d_context())
                    } else {
                        Ok(Value::Null)
                    }
                }
                "scrollIntoView" | "scrollTo" | "setPointerCapture" | "releasePointerCapture" => Ok(Value::Undefined),
                "remove" => {
                    host.doc.detach(*id);
                    host.dom_dirty = true;
                    Ok(Value::Undefined)
                }
                "cloneNode" => {
                    let deep = args.first().is_some_and(|v| v.is_truthy());
                    let cloned = if deep {
                        let copy = host.doc.clone();
                        copy_subtree(&copy, *id, host.doc)
                    } else if let Some(el) = host.doc.element(*id).cloned() {
                        host.doc.create_element(&el.tag, el.attrs)
                    } else {
                        host.doc.create_text(host.doc.text_content(*id))
                    };
                    Ok(Value::DomNode(cloned))
                }
                "contains" => {
                    let found = if let Some(Value::DomNode(other)) = args.first() {
                        *other == *id || collect_descendants(host.doc, *id).contains(other)
                    } else {
                        false
                    };
                    Ok(Value::Bool(found))
                }
                "matches" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Bool(matches_selector_str(host.doc, *id, &sel)))
                }
                "closest" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let mut cur = Some(*id);
                    while let Some(c) = cur {
                        if matches_selector_str(host.doc, c, &sel) {
                            return Ok(Value::DomNode(c));
                        }
                        cur = host.doc.get(c).parent;
                    }
                    Ok(Value::Null)
                }
                "querySelector" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let found = collect_descendants(host.doc, *id)
                        .into_iter()
                        .find(|&nid| matches_selector_str(host.doc, nid, &sel));
                    Ok(found.map(Value::DomNode).unwrap_or(Value::Null))
                }
                "querySelectorAll" => {
                    let sel = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let found = collect_descendants(host.doc, *id)
                        .into_iter()
                        .filter(|&nid| matches_selector_str(host.doc, nid, &sel))
                        .map(Value::DomNode)
                        .collect();
                    Ok(Value::Array(Rc::new(RefCell::new(found))))
                }
                "addEventListener" => {
                    let ev = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                    self.node_listeners.entry((id.0, ev)).or_default().push(cb);
                    Ok(Value::Undefined)
                }
                "click" => {
                    let prevented = self.dispatch_node_event(*id, "click", host);
                    if !prevented {
                        if let Some(el) = host.doc.element(*id) {
                            if el.tag == "a" {
                                if let Some(href) = el.get_attr("href").map(|s| s.to_string()) {
                                    if !href.starts_with("javascript:") && !href.starts_with('#') {
                                        host.pending_navigations.push(PendingNav {
                                            url: href,
                                            method: "GET".into(),
                                            content_type: String::new(),
                                            body: Vec::new(),
                                        });
                                    }
                                }
                            } else if (el.tag == "button" && !el.get_attr("type").is_some_and(|t| t.eq_ignore_ascii_case("button")))
                                || (el.tag == "input" && el.get_attr("type").is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "submit" | "image")))
                            {
                                if let Some(fid) = find_form_for_element(host.doc, *id) {
                                    queue_form_submit(host, fid, Some(*id));
                                }
                            }
                        }
                    }
                    Ok(Value::Undefined)
                }
                "submit" => {
                    if let Some(fid) = find_form_for_element(host.doc, *id) {
                        queue_form_submit(host, fid, None);
                    }
                    Ok(Value::Undefined)
                }
                "focus" => {
                    host.doc.focused = Some(*id);
                    host.dom_dirty = true;
                    Ok(Value::Undefined)
                }
                "blur" => {
                    if host.doc.focused == Some(*id) {
                        host.doc.focused = None;
                        host.dom_dirty = true;
                    }
                    Ok(Value::Undefined)
                }
                "getBoundingClientRect" => {
                    let r = Rc::new(RefCell::new(JsObj::default()));
                    let mut rm = r.borrow_mut();
                    rm.props.insert("top".into(), Value::Number(16.0));
                    rm.props.insert("left".into(), Value::Number(16.0));
                    rm.props.insert("right".into(), Value::Number(136.0));
                    rm.props.insert("bottom".into(), Value::Number(48.0));
                    rm.props.insert("width".into(), Value::Number(120.0));
                    rm.props.insert("height".into(), Value::Number(32.0));
                    rm.props.insert("x".into(), Value::Number(16.0));
                    rm.props.insert("y".into(), Value::Number(16.0));
                    drop(rm);
                    Ok(Value::Object(r))
                }
                _ => Ok(Value::Undefined),
            },
            Value::DomClassList(id) => match method {
                "add" => {
                    if let Some(el) = host.doc.element_mut(*id) {
                        for a in args {
                            let c = a.to_js_string();
                            if !c.is_empty() && !el.has_class(&c) {
                                el.classes.push(c);
                            }
                        }
                        let joined = el.classes.join(" ");
                        el.set_attr("class", &joined);
                        host.dom_dirty = true;
                    }
                    Ok(Value::Undefined)
                }
                "remove" => {
                    if let Some(el) = host.doc.element_mut(*id) {
                        let rem: Vec<String> = args.iter().map(|a| a.to_js_string()).collect();
                        el.classes.retain(|c| !rem.contains(c));
                        let joined = el.classes.join(" ");
                        el.set_attr("class", &joined);
                        host.dom_dirty = true;
                    }
                    Ok(Value::Undefined)
                }
                "toggle" => {
                    let c = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let force = args.get(1).map(|v| v.is_truthy());
                    let mut present = false;
                    if let Some(el) = host.doc.element_mut(*id) {
                        let currently = el.has_class(&c);
                        let want = force.unwrap_or(!currently);
                        if want && !currently {
                            el.classes.push(c);
                        } else if !want && currently {
                            el.classes.retain(|x| x != &c);
                        }
                        present = want;
                        let joined = el.classes.join(" ");
                        el.set_attr("class", &joined);
                        host.dom_dirty = true;
                    }
                    Ok(Value::Bool(present))
                }
                "replace" => {
                    let old_c = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    let new_c = args.get(1).map(|v| v.to_js_string()).unwrap_or_default();
                    if let Some(el) = host.doc.element_mut(*id) {
                        el.classes.retain(|x| x != &old_c);
                        if !new_c.is_empty() && !el.has_class(&new_c) {
                            el.classes.push(new_c);
                        }
                        let joined = el.classes.join(" ");
                        el.set_attr("class", &joined);
                        host.dom_dirty = true;
                    }
                    Ok(Value::Undefined)
                }
                "contains" => {
                    let c = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    Ok(Value::Bool(host.doc.element(*id).is_some_and(|e| e.has_class(&c))))
                }
                _ => Ok(Value::Undefined),
            },
            Value::Promise(p) => match method {
                "then" => {
                    let on_ok = args.first().cloned().filter(|v| !matches!(v, Value::Undefined | Value::Null));
                    let on_err = args.get(1).cloned().filter(|v| !matches!(v, Value::Undefined | Value::Null));
                    let child = Rc::new(RefCell::new(PromiseState {
                        settled: None,
                        on_fulfilled: Vec::new(),
                        on_rejected: Vec::new(),
                    }));
                    let settled = p.borrow().settled.clone();
                    if let Some(outcome) = settled {
                        let next_out = match outcome {
                            Ok(v) => match on_ok {
                                Some(cb) => self.call_value(cb, Value::Undefined, &[v], fuel, depth + 1, host).map_err(Value::String),
                                None => Ok(v),
                            },
                            Err(e) => match on_err {
                                Some(cb) => self.call_value(cb, Value::Undefined, &[e], fuel, depth + 1, host).map_err(Value::String),
                                None => Err(e),
                            },
                        };
                        self.settle_promise(child.clone(), next_out, fuel, depth + 1, host);
                    } else {
                        let mut pm = p.borrow_mut();
                        pm.on_fulfilled.push((on_ok, child.clone()));
                        pm.on_rejected.push((on_err, child.clone()));
                    }
                    Ok(Value::Promise(child))
                }
                "catch" => {
                    let on_err = args.first().cloned().filter(|v| !matches!(v, Value::Undefined | Value::Null));
                    let child = Rc::new(RefCell::new(PromiseState {
                        settled: None,
                        on_fulfilled: Vec::new(),
                        on_rejected: Vec::new(),
                    }));
                    let settled = p.borrow().settled.clone();
                    if let Some(outcome) = settled {
                        let next_out = match outcome {
                            Ok(v) => Ok(v),
                            Err(e) => match on_err {
                                Some(cb) => self.call_value(cb, Value::Undefined, &[e], fuel, depth + 1, host).map_err(Value::String),
                                None => Err(e),
                            },
                        };
                        self.settle_promise(child.clone(), next_out, fuel, depth + 1, host);
                    } else {
                        let mut pm = p.borrow_mut();
                        pm.on_fulfilled.push((None, child.clone()));
                        pm.on_rejected.push((on_err, child.clone()));
                    }
                    Ok(Value::Promise(child))
                }
                "finally" => {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let _ = self.call_value(cb, Value::Undefined, &[], fuel, depth + 1, host);
                    Ok(obj.clone())
                }
                _ => Ok(Value::Undefined),
            },
            Value::Object(o) => {
                if method == "text" {
                    if let Some(Value::String(s)) = o.borrow().props.get("_text") {
                        return Ok(Value::Promise(Rc::new(RefCell::new(PromiseState {
                            settled: Some(Ok(Value::String(s.clone()))),
                            on_fulfilled: Vec::new(),
                            on_rejected: Vec::new(),
                        }))));
                    }
                }
                if method == "json" {
                    if let Some(Value::String(s)) = o.borrow().props.get("_text").cloned() {
                        let parsed = parse_json(&s).unwrap_or(Value::Null);
                        return Ok(Value::Promise(Rc::new(RefCell::new(PromiseState {
                            settled: Some(Ok(parsed)),
                            on_fulfilled: Vec::new(),
                            on_rejected: Vec::new(),
                        }))));
                    }
                }
                if method == "hasOwnProperty" {
                    let k = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                    return Ok(Value::Bool(o.borrow().props.contains_key(&k)));
                }
                let fn_val = self.get_prop(obj, method, host);
                self.call_value(fn_val, obj.clone(), args, fuel, depth, host)
            }
            _ => {
                let fn_val = self.get_prop(obj, method, host);
                if matches!(fn_val, Value::Undefined) {
                    Ok(Value::Undefined)
                } else {
                    self.call_value(fn_val, obj.clone(), args, fuel, depth, host)
                }
            }
        }
    }
}

fn queue_form_submit(host: &mut JsHost<'_>, form_id: NodeId, submitter: Option<NodeId>) {
    let sub = collect_form_submission(host.doc, form_id, submitter);
    let encoded = encode_form_urlencoded(&sub.fields);
    if sub.method == "POST" {
        host.pending_navigations.push(PendingNav {
            url: sub.action,
            method: "POST".into(),
            content_type: "application/x-www-form-urlencoded".into(),
            body: encoded.into_bytes(),
        });
    } else {
        let base_no_hash = sub.action.split('#').next().unwrap_or(&sub.action);
        let base_no_q = base_no_hash.split('?').next().unwrap_or(base_no_hash);
        let target = if encoded.is_empty() {
            base_no_q.to_string()
        } else {
            format!("{base_no_q}?{encoded}")
        };
        host.pending_navigations.push(PendingNav {
            url: target,
            method: "GET".into(),
            content_type: String::new(),
            body: Vec::new(),
        });
    }
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Value({})", self.to_js_string())
    }
}

impl Value {
    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::String(s) => !s.is_empty(),
            _ => true,
        }
    }

    pub fn to_number(&self) -> f64 {
        match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => if *b { 1.0 } else { 0.0 },
            Value::Number(n) => *n,
            Value::String(s) => {
                let t = s.trim();
                if t.is_empty() { 0.0 } else { t.parse::<f64>().unwrap_or(f64::NAN) }
            }
            _ => f64::NAN,
        }
    }

    pub fn to_js_string(&self) -> String {
        match self {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(b) => if *b { "true".into() } else { "false".into() },
            Value::Number(n) => {
                if n.is_nan() {
                    "NaN".into()
                } else if n.is_infinite() {
                    if *n > 0.0 { "Infinity".into() } else { "-Infinity".into() }
                } else if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            Value::String(s) => s.clone(),
            Value::Regex(p, f) => format!("/{p}/{f}"),
            Value::Array(a) => a.borrow().iter().map(|v| v.to_js_string()).collect::<Vec<_>>().join(","),
            Value::Object(_) | Value::DomStyle(_) | Value::DomClassList(_) | Value::MapObj(_) | Value::SetObj(_) | Value::IntersectionObserverObj(_) | Value::TreeWalkerObj(_) => "[object Object]".into(),
            Value::DomNode(_) | Value::ParsedDomNode(_, _) => "[object HTMLElement]".into(),
            Value::DocumentObj | Value::ParsedDoc(_) => "[object HTMLDocument]".into(),
            Value::WindowObj => "[object Window]".into(),
            Value::LocationObj => "[object Location]".into(),
            Value::NavigatorObj => "[object Navigator]".into(),
            Value::HistoryObj => "[object History]".into(),
            Value::StorageObj(_) => "[object Storage]".into(),
            Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _) => "function() { [native] }".into(),
            Value::Promise(_) => "[object Promise]".into(),
            Value::ConsoleObj => "[object Console]".into(),
            Value::MathObj => "[object Math]".into(),
            Value::JsonObj => "[object JSON]".into(),
        }
    }

    pub fn type_of(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _) => "function",
            _ => "object",
        }
    }
}

fn eval_bin(op: BinOp, l: Value, r: Value) -> Value {
    match op {
        BinOp::Add => match (&l, &r) {
            (Value::String(a), _) => Value::String(format!("{a}{}", r.to_js_string())),
            (_, Value::String(b)) => Value::String(format!("{}{b}", l.to_js_string())),
            _ => Value::Number(l.to_number() + r.to_number()),
        },
        BinOp::Sub => Value::Number(l.to_number() - r.to_number()),
        BinOp::Mul => Value::Number(l.to_number() * r.to_number()),
        BinOp::Div => Value::Number(l.to_number() / r.to_number()),
        BinOp::Mod => Value::Number(l.to_number() % r.to_number()),
        BinOp::Pow => Value::Number(l.to_number().powf(r.to_number())),
        BinOp::And => if l.is_truthy() { r } else { l },
        BinOp::Or => if l.is_truthy() { l } else { r },
        BinOp::Nullish => if matches!(l, Value::Null | Value::Undefined) { r } else { l },
        BinOp::StrictEq => Value::Bool(strict_eq(&l, &r)),
        BinOp::StrictNe => Value::Bool(!strict_eq(&l, &r)),
        BinOp::Eq => Value::Bool(loose_eq(&l, &r)),
        BinOp::Ne => Value::Bool(!loose_eq(&l, &r)),
        BinOp::Lt => match (&l, &r) {
            (Value::String(a), Value::String(b)) => Value::Bool(a < b),
            _ => Value::Bool(l.to_number() < r.to_number()),
        },
        BinOp::Le => match (&l, &r) {
            (Value::String(a), Value::String(b)) => Value::Bool(a <= b),
            _ => Value::Bool(l.to_number() <= r.to_number()),
        },
        BinOp::Gt => match (&l, &r) {
            (Value::String(a), Value::String(b)) => Value::Bool(a > b),
            _ => Value::Bool(l.to_number() > r.to_number()),
        },
        BinOp::Ge => match (&l, &r) {
            (Value::String(a), Value::String(b)) => Value::Bool(a >= b),
            _ => Value::Bool(l.to_number() >= r.to_number()),
        },
        BinOp::BitAnd => Value::Number((l.to_number() as i32 & r.to_number() as i32) as f64),
        BinOp::BitOr => Value::Number((l.to_number() as i32 | r.to_number() as i32) as f64),
        BinOp::BitXor => Value::Number((l.to_number() as i32 ^ r.to_number() as i32) as f64),
        BinOp::Shl => Value::Number((l.to_number() as i32).wrapping_shl(r.to_number() as u32) as f64),
        BinOp::Shr => Value::Number((l.to_number() as i32).wrapping_shr(r.to_number() as u32) as f64),
        BinOp::UShr => Value::Number(((l.to_number() as i32 as u32).wrapping_shr(r.to_number() as u32)) as f64),
        BinOp::In => match r {
            Value::Object(o) => Value::Bool(o.borrow().props.contains_key(&l.to_js_string())),
            _ => Value::Bool(false),
        },
        BinOp::Instanceof => {
            let hit = match (&l, &r) {
                (Value::Regex(_, _), Value::NativeFn(NativeFnKind::RegExpCtor)) => true,
                (Value::MapObj(_), Value::NativeFn(NativeFnKind::MapCtor)) => true,
                (Value::SetObj(_), Value::NativeFn(NativeFnKind::SetCtor)) => true,
                (Value::Array(_), Value::Object(_)) => false,
                (Value::Object(o), Value::Function(f)) => {
                    if let Some(Value::Object(fproto)) = f.props.borrow().props.get("prototype") {
                        let mut cur = o.borrow().proto.clone();
                        let mut found = false;
                        while let Some(p) = cur {
                            if Rc::ptr_eq(&p, fproto) {
                                found = true;
                                break;
                            }
                            cur = p.borrow().proto.clone();
                        }
                        found
                    } else {
                        false
                    }
                }
                _ => false,
            };
            Value::Bool(hit)
        }
    }
}

fn strict_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::DomNode(x), Value::DomNode(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => Rc::ptr_eq(x, y),
        (Value::Object(x), Value::Object(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

fn loose_eq(a: &Value, b: &Value) -> bool {
    if std::mem::discriminant(a) == std::mem::discriminant(b) {
        return strict_eq(a, b);
    }
    match (a, b) {
        (Value::Null, Value::Undefined) | (Value::Undefined, Value::Null) => true,
        (Value::Number(n), Value::String(s)) | (Value::String(s), Value::Number(n)) => {
            *n == Value::String(s.clone()).to_number()
        }
        (Value::Bool(_), _) | (_, Value::Bool(_)) => a.to_number() == b.to_number(),
        _ => false,
    }
}

fn norm_slice_idx(i: isize, len: isize) -> usize {
    if i < 0 {
        (len + i).max(0) as usize
    } else {
        i.min(len) as usize
    }
}

fn collect_descendants(doc: &Document, root: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = doc.children(root);
    stack.reverse();
    while let Some(id) = stack.pop() {
        out.push(id);
        let mut ch = doc.children(id);
        ch.reverse();
        stack.extend(ch);
    }
    out
}

fn insert_node_or_fragment(doc: &mut Document, parent: NodeId, node: NodeId, before: Option<NodeId>) {
    let is_frag = doc.element(node).is_some_and(|e| e.tag == "#fragment");
    if is_frag {
        let items = doc.children(node);
        for c in items {
            if let Some(ref_c) = before {
                doc.insert_before(parent, c, ref_c);
            } else {
                doc.append_child(parent, c);
            }
        }
    } else if let Some(ref_c) = before {
        doc.insert_before(parent, node, ref_c);
    } else {
        doc.append_child(parent, node);
    }
}

fn set_inline_style_prop(host: &mut JsHost<'_>, id: NodeId, css_prop: &str, css_val: &str) {
    if let Some(el) = host.doc.element_mut(id) {
        let prev = el.get_attr("style").unwrap_or("").to_string();
        let mut kept: Vec<String> = prev
            .split(';')
            .map(str::trim)
            .filter(|decl| {
                !decl.is_empty()
                    && decl
                        .split_once(':')
                        .is_none_or(|(k, _)| !k.trim().eq_ignore_ascii_case(css_prop))
            })
            .map(str::to_string)
            .collect();
        if !css_val.is_empty() {
            kept.push(format!("{css_prop}: {css_val}"));
        }
        let next = kept.join("; ");
        el.set_attr("style", &next);
        host.dom_dirty = true;
    }
}

fn make_canvas_2d_context() -> Value {
    let o = Rc::new(RefCell::new(JsObj::default()));
    {
        let mut om = o.borrow_mut();
        for m in [
            "clearRect",
            "fillRect",
            "strokeRect",
            "beginPath",
            "closePath",
            "moveTo",
            "lineTo",
            "arc",
            "quadraticCurveTo",
            "bezierCurveTo",
            "rect",
            "fill",
            "stroke",
            "clip",
            "save",
            "restore",
            "translate",
            "rotate",
            "scale",
            "setTransform",
            "resetTransform",
            "drawImage",
            "fillText",
            "strokeText",
        ] {
            om.props.insert(m.into(), Value::NativeFn(NativeFnKind::Noop));
        }
        om.props.insert("measureText".into(), Value::NativeFn(NativeFnKind::CanvasMeasureText));
        om.props.insert("createLinearGradient".into(), Value::NativeFn(NativeFnKind::CanvasCreateGradient));
        om.props.insert("createRadialGradient".into(), Value::NativeFn(NativeFnKind::CanvasCreateGradient));
        om.props.insert("fillStyle".into(), Value::String("#000000".into()));
        om.props.insert("strokeStyle".into(), Value::String("#000000".into()));
        om.props.insert("lineWidth".into(), Value::Number(1.0));
        om.props.insert("globalAlpha".into(), Value::Number(1.0));
    }
    Value::Object(o)
}

impl JsRuntime {
    fn collect_tree_walker(
        &mut self,
        root: NodeId,
        what_to_show: u32,
        filter: &Value,
        fuel: &mut usize,
        depth: usize,
        host: &mut JsHost<'_>,
    ) -> Result<Vec<NodeId>, String> {
        let mut out = Vec::new();
        let mut stack = host.doc.children(root);
        stack.reverse();
        while let Some(nid) = stack.pop() {
            let (is_elem, is_text) = match host.doc.get(nid).kind {
                NodeKind::Element(_) => (true, false),
                NodeKind::Text(_) => (false, true),
                _ => (false, false),
            };
            let show_match = (is_elem && (what_to_show & 1) != 0) || (is_text && (what_to_show & 4) != 0);
            let mut verdict = if show_match { 1 } else { 3 }; // FILTER_ACCEPT vs FILTER_SKIP
            if show_match && !matches!(filter, Value::Undefined | Value::Null) {
                let res = match filter {
                    Value::Object(_) => {
                        let acc = self.get_prop(filter, "acceptNode", host);
                        if matches!(acc, Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _)) {
                            self.call_value(acc, filter.clone(), &[Value::DomNode(nid)], fuel, depth, host)?
                        } else {
                            Value::Number(1.0)
                        }
                    }
                    Value::Function(_) | Value::NativeFn(_) | Value::BoundFn(_, _, _) => {
                        self.call_value(filter.clone(), Value::Undefined, &[Value::DomNode(nid)], fuel, depth, host)?
                    }
                    _ => Value::Number(1.0),
                };
                verdict = res.to_number() as i32;
            }
            if verdict == 2 && is_elem {
                continue; // FILTER_REJECT skips subtree for Elements
            }
            if verdict == 1 && show_match {
                out.push(nid);
            }
            let mut ch = host.doc.children(nid);
            ch.reverse();
            stack.extend(ch);
        }
        Ok(out)
    }
}

fn copy_subtree(src: &Document, node: NodeId, dst: &mut Document) -> NodeId {
    let copied = match &src.get(node).kind {
        NodeKind::Element(e) => dst.create_element(&e.tag, e.attrs.clone()),
        NodeKind::Text(t) => dst.create_text(t.clone()),
        NodeKind::Comment(c) => dst.create_comment(c.clone()),
        NodeKind::Document => dst.create_element("div", Vec::new()),
    };
    for c in src.children(node) {
        let cc = copy_subtree(src, c, dst);
        dst.append_child(copied, cc);
    }
    copied
}

fn camel_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for ch in s.chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn kebab_to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper = false;
    for ch in s.chars() {
        if ch == '-' {
            upper = true;
        } else if upper {
            out.push(ch.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn resolve_url_with_base(raw: &str, base: &str) -> String {
    if raw.contains("://") {
        return raw.to_string();
    }
    let bp = split_url_parts(base);
    if raw.starts_with("//") && !bp.0.is_empty() {
        return format!("{}{raw}", bp.0);
    }
    if bp.6.is_empty() {
        return raw.to_string();
    }
    if raw.starts_with('/') {
        format!("{}{raw}", bp.6)
    } else if raw.starts_with('?') || raw.starts_with('#') {
        format!("{}{}{raw}", bp.6, bp.3)
    } else {
        let dir = match bp.3.rfind('/') {
            Some(idx) => &bp.3[..=idx],
            None => "/",
        };
        format!("{}{dir}{raw}", bp.6)
    }
}

fn split_url_parts(raw: &str) -> (String, String, String, String, String, String, String) {
    let (before_hash, hash) = match raw.find('#') {
        Some(i) => (&raw[..i], format!("#{}", &raw[i + 1..])),
        None => (raw, String::new()),
    };
    let (before_q, search) = match before_hash.find('?') {
        Some(i) => (&before_hash[..i], format!("?{}", &before_hash[i + 1..])),
        None => (before_hash, String::new()),
    };
    let (protocol, rest) = match before_q.split_once("://") {
        Some((p, r)) => (format!("{}:", p.to_ascii_lowercase()), r),
        None => (String::new(), before_q),
    };
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let hostname = host.split(':').next().unwrap_or(host);
    let origin = if protocol.is_empty() || host.is_empty() {
        String::new()
    } else {
        format!("{protocol}//{host}")
    };
    (
        protocol,
        host.to_string(),
        hostname.to_string(),
        path.to_string(),
        search,
        hash,
        origin,
    )
}

fn percent_encode_js(s: &str, keep_uri_chars: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let keep = matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')')
            || (keep_uri_chars && matches!(b, b';' | b',' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'#'));
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn percent_decode_js(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64_encode(input: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        out.push(TBL[b0 >> 2] as char);
        out.push(TBL[((b0 & 3) << 4) | (b1 >> 4)] as char);
        out.push(if chunk.len() > 1 { TBL[((b1 & 15) << 2) | (b2 >> 6)] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[b2 & 63] as char } else { '=' });
    }
    out
}

fn base64_decode(input: &str) -> String {
    let mut out = Vec::new();
    let mut vals = [0u8; 4];
    let mut c = 0usize;
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 64,
            _ if b.is_ascii_whitespace() => continue,
            _ => continue,
        };
        vals[c] = v;
        c += 1;
        if c == 4 {
            out.push((vals[0] << 2) | (vals[1] >> 4));
            if vals[2] != 64 {
                out.push((vals[1] << 4) | (vals[2] >> 2));
            }
            if vals[3] != 64 {
                out.push((vals[2] << 6) | vals[3]);
            }
            c = 0;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// -----------------------------------------------------------------------------
// Pure-Rust JSON.parse & JSON.stringify
// -----------------------------------------------------------------------------

pub fn parse_json(src: &str) -> Result<Value, String> {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let v = parse_json_val(src, bytes, &mut i)?;
    Ok(v)
}

fn skip_ws(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn parse_json_val(src: &str, bytes: &[u8], i: &mut usize) -> Result<Value, String> {
    skip_ws(bytes, i);
    if *i >= bytes.len() {
        return Err("Unexpected end of JSON".into());
    }
    match bytes[*i] {
        b'{' => {
            *i += 1;
            let obj = Rc::new(RefCell::new(JsObj::default()));
            skip_ws(bytes, i);
            if *i < bytes.len() && bytes[*i] == b'}' {
                *i += 1;
                return Ok(Value::Object(obj));
            }
            loop {
                skip_ws(bytes, i);
                let key = parse_json_str(src, bytes, i)?;
                skip_ws(bytes, i);
                if *i >= bytes.len() || bytes[*i] != b':' {
                    return Err("Expected ':' in JSON object".into());
                }
                *i += 1;
                let val = parse_json_val(src, bytes, i)?;
                obj.borrow_mut().props.insert(key, val);
                skip_ws(bytes, i);
                if *i < bytes.len() && bytes[*i] == b',' {
                    *i += 1;
                } else {
                    break;
                }
            }
            if *i < bytes.len() && bytes[*i] == b'}' {
                *i += 1;
                Ok(Value::Object(obj))
            } else {
                Err("Expected '}' in JSON object".into())
            }
        }
        b'[' => {
            *i += 1;
            let mut items = Vec::new();
            skip_ws(bytes, i);
            if *i < bytes.len() && bytes[*i] == b']' {
                *i += 1;
                return Ok(Value::Array(Rc::new(RefCell::new(items))));
            }
            loop {
                items.push(parse_json_val(src, bytes, i)?);
                skip_ws(bytes, i);
                if *i < bytes.len() && bytes[*i] == b',' {
                    *i += 1;
                } else {
                    break;
                }
            }
            if *i < bytes.len() && bytes[*i] == b']' {
                *i += 1;
                Ok(Value::Array(Rc::new(RefCell::new(items))))
            } else {
                Err("Expected ']' in JSON array".into())
            }
        }
        b'"' => Ok(Value::String(parse_json_str(src, bytes, i)?)),
        b't' if bytes[*i..].starts_with(b"true") => {
            *i += 4;
            Ok(Value::Bool(true))
        }
        b'f' if bytes[*i..].starts_with(b"false") => {
            *i += 5;
            Ok(Value::Bool(false))
        }
        b'n' if bytes[*i..].starts_with(b"null") => {
            *i += 4;
            Ok(Value::Null)
        }
        _ => {
            let start = *i;
            while *i < bytes.len()
                && (bytes[*i].is_ascii_digit() || matches!(bytes[*i], b'-' | b'+' | b'.' | b'e' | b'E'))
            {
                *i += 1;
            }
            let num: f64 = src[start..*i].parse().map_err(|_| "Invalid JSON number")?;
            Ok(Value::Number(num))
        }
    }
}

fn parse_json_str(src: &str, bytes: &[u8], i: &mut usize) -> Result<String, String> {
    if *i >= bytes.len() || bytes[*i] != b'"' {
        return Err("Expected JSON string".into());
    }
    *i += 1;
    let mut out = String::new();
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'"' {
            *i += 1;
            return Ok(out);
        }
        if b == b'\\' && *i + 1 < bytes.len() {
            *i += 1;
            match bytes[*i] {
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                other => out.push(other as char),
            }
            *i += 1;
        } else {
            let ch = src[*i..].chars().next().unwrap();
            out.push(ch);
            *i += ch.len_utf8();
        }
    }
    Err("Unterminated JSON string".into())
}

pub fn stringify_json(v: &Value) -> String {
    match v {
        Value::Null | Value::Undefined => "null".into(),
        Value::Bool(b) => if *b { "true".into() } else { "false".into() },
        Value::Number(n) => if n.is_finite() { Value::Number(*n).to_js_string() } else { "null".into() },
        Value::String(s) => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")),
        Value::Array(a) => {
            let parts: Vec<String> = a.borrow().iter().map(stringify_json).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(o) => {
            let parts: Vec<String> = o
                .borrow()
                .props
                .iter()
                .map(|(k, v)| format!("\"{}\":{}", k.replace('"', "\\\""), stringify_json(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        _ => "null".into(),
    }
}
