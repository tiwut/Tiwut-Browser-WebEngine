use tiwut_dom::html::parse_html;
use tiwut_js::{JsHost, JsRuntime};

#[test]
fn js_closures_arrays_json_and_fuel_sandbox() {
    let mut doc = parse_html("<html><body><div id='out'>init</div><button id='btn'>Go</button></body></html>");
    let mut rt = JsRuntime::new();
    let mut host = JsHost::new(&mut doc, "https://tiwut.test/".into());

    let code = r#"
        function makeCounter(start) {
            let n = start;
            return () => { n += 1; return n; };
        }
        const inc = makeCounter(10);
        const nums = [1, 2, 3, 4].map(x => x * 2).filter(x => x > 4);
        const parsed = JSON.parse('{"ok": true, "val": 42}');
        const el = document.getElementById("out");
        el.innerHTML = `<span>${inc()}-${inc()}-${nums.join(",")}-${parsed.val}</span>`;
        el.classList.add("updated");
        console.log("done", el.textContent);
    "#;
    rt.eval(code, &mut host).expect("eval js");

    assert!(host.dom_dirty);
    assert_eq!(host.console_logs, vec!["done 11-12-6,8-42"]);
    let out = host.doc.find_by_id("out").unwrap();
    assert!(host.doc.element(out).unwrap().has_class("updated"));
    assert_eq!(host.doc.text_content(out), "11-12-6,8-42");

    // Verify sandbox fuel stops infinite loops safely without hanging.
    let err = rt.eval("while (true) {}", &mut host).unwrap_err();
    assert!(err.contains("fuel"));
}

#[test]
fn js_event_listener_dispatch() {
    let mut doc = parse_html("<html><body><div id='wrap'><button id='b'>0</button></div></body></html>");
    let mut rt = JsRuntime::new();
    let mut host = JsHost::new(&mut doc, "https://tiwut.test/".into());
    rt.eval(
        r#"
        let clicks = 0;
        let bubbled = false;
        const b = document.getElementById("b");
        const w = document.getElementById("wrap");
        w.addEventListener("click", () => { bubbled = true; });
        b.addEventListener("click", (e) => {
            clicks += 1;
            e.target.textContent = "clicked:" + clicks;
            e.preventDefault();
        });
        "#,
        &mut host,
    )
    .unwrap();
    let btn = host.doc.find_by_id("b").unwrap();
    let prevented = rt.dispatch_node_event(btn, "click", &mut host);
    assert!(prevented);
    assert_eq!(host.doc.text_content(btn), "clicked:1");
    assert_eq!(rt.eval("bubbled", &mut host).unwrap().is_truthy(), true);
}

#[test]
fn js_regex_void_comma_location_and_form_post() {
    let mut doc = parse_html(
        r#"<!doctype html><html class="client-nojs"><body>
            <form id="f" action="/save" method="POST">
              <input type="hidden" name="consent" value="true">
              <button id="sub" type="submit" name="ok" value="1">Accept</button>
            </form>
        </body></html>"#,
    );
    let mut rt = JsRuntime::new();
    let mut host = JsHost::new(&mut doc, "https://example.org/page".into());

    rt.eval(
        r#"
        var c = document.documentElement.className;
        document.documentElement.className = c.replace(/(^|\s)client-nojs(\s|$)/, "$1client-js$2");
        const a = [1, , 3];
        const x = (void 0, a[0] + a[2], "hi".replace(/h/i, "H"));
        function sum(head, ...rest) { return head + rest.length; }
        const obj = { ["k" + 1]: sum.call(null, 10, 20, 30) };
        const t = x === "Hi" ? .5 : 1.5;
        const t2 = x === "Hi"?.5:1.5;
        if (x === "Hi" && obj.k1 === 12 && t === 0.5 && t2 === 0.5) {
            document.getElementById("sub").click();
        }
        "#,
        &mut host,
    )
    .unwrap();

    assert_eq!(
        host.doc.element(host.doc.document_element().unwrap()).unwrap().classes,
        vec!["client-js".to_string()]
    );
    assert_eq!(host.pending_navigations.len(), 1);
    assert_eq!(host.pending_navigations[0].method, "POST");
    assert_eq!(host.pending_navigations[0].url, "/save");
    let body_str = String::from_utf8_lossy(&host.pending_navigations[0].body);
    assert!(body_str.contains("consent=true") && body_str.contains("ok=1"), "body={body_str}");
}
