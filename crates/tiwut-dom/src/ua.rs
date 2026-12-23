use crate::css::{parse_stylesheet, Stylesheet};

pub fn ua_stylesheet(_dark_mode: bool) -> Stylesheet {
    let css = r#"
        html { display: block; color: #1e1e1e; }
        head, script, style, meta, link, title, noscript, template, datalist { display: none !important; }
        input[type="hidden"] { display: none !important; }
        [hidden] { display: none !important; }
        body { display: block; margin: 8px; font-family: system-ui; font-size: 16px; line-height: 1.5; }
        div, section, article, aside, header, footer, main, nav, figure, figcaption, form, fieldset, address, center { display: block; }
        center { text-align: center; }
        p, blockquote, pre, ul, ol, dl { display: block; margin: 1em 0; }
        blockquote { margin: 1em 28px; }
        h1 { display: block; font-size: 2em; font-weight: 700; margin: 0.67em 0; line-height: 1.25; }
        h2 { display: block; font-size: 1.5em; font-weight: 700; margin: 0.75em 0; line-height: 1.3; }
        h3 { display: block; font-size: 1.17em; font-weight: 700; margin: 0.83em 0; line-height: 1.35; }
        h4 { display: block; font-size: 1em; font-weight: 700; margin: 1em 0; }
        h5 { display: block; font-size: 0.83em; font-weight: 700; margin: 1.2em 0; }
        h6 { display: block; font-size: 0.67em; font-weight: 700; margin: 1.5em 0; }
        small { font-size: 0.833em; }
        sub, sup { font-size: 0.75em; }
        strong, b { font-weight: 700; }
        em, i, cite, var { font-style: italic; }
        code, pre, kbd, samp, tt { font-family: monospace; font-size: 0.92em; }
        code { background-color: #f0f0f0; padding: 1px 4px; border-radius: 4px; }
        pre { white-space: pre; background-color: #f0f0f0; padding: 12px; border-radius: 8px; overflow-x: auto; }
        a { color: #1a0dab; text-decoration: underline; cursor: pointer; }
        a:visited { color: #681da8; }
        ul, ol { padding-left: 28px; }
        ul li { display: list-item; list-style-type: disc; }
        ol li { display: list-item; }
        hr { display: block; height: 1px; background-color: #cccccc; margin: 16px 0; border: none; }
        table { display: table; border-collapse: collapse; margin: 8px 0; }
        thead, tbody, tfoot { display: block; }
        tr { display: table-row; }
        td, th { display: table-cell; padding: 4px 6px; }
        table[border]:not([border="0"]) td, table[border]:not([border="0"]) th { border: 1px solid #cccccc; }
        th { font-weight: 700; }
        img, svg { display: inline-block; }
        button, input[type="submit"], input[type="button"], input[type="reset"] {
            display: inline-block;
            padding: 6px 14px;
            border-radius: 6px;
            border: 1px solid #c6c6c6;
            background-color: #f2f2f2;
            color: #1e1e1e;
            font-size: 14px;
            font-weight: 500;
            cursor: pointer;
        }
        input, textarea, select {
            display: inline-block;
            padding: 6px 10px;
            border-radius: 6px;
            border: 1px solid #c6c6c6;
            background-color: #ffffff;
            color: #1e1e1e;
            font-size: 14px;
            cursor: text;
        }
        input[type="checkbox"], input[type="radio"] {
            width: 16px;
            height: 16px;
            padding: 0;
            cursor: pointer;
        }
    "#;
    parse_stylesheet(css)
}
