//! From-scratch HTML5 tokenizer and tree builder.

use crate::dom::{Document, NodeId, NodeKind};

pub fn is_void_element(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta"
            | "param" | "source" | "track" | "wbr"
    )
}

fn is_raw_text_element(tag: &str, scripting: bool) -> bool {
    matches!(tag, "script" | "style" | "textarea" | "title" | "xmp")
        || (scripting && tag == "noscript")
}

pub fn parse_html(input: &str) -> Document {
    parse_html_with_scripting(input, true)
}

pub fn parse_html_with_scripting(input: &str, scripting: bool) -> Document {
    let mut doc = Document::new();
    let html_id = doc.create_element("html", Vec::new());
    doc.append_child(doc.root, html_id);
    let head_id = doc.create_element("head", Vec::new());
    doc.append_child(html_id, head_id);
    let body_id = doc.create_element("body", Vec::new());
    doc.append_child(html_id, body_id);

    parse_into_document(input, &mut doc, html_id, head_id, body_id, false, scripting);
    doc
}

pub fn parse_fragment(input: &str) -> (Document, Vec<NodeId>) {
    let mut doc = Document::new();
    let frag_root = doc.root;
    parse_into_document(input, &mut doc, frag_root, frag_root, frag_root, true, true);
    let children = doc.children(frag_root);
    (doc, children)
}

fn parse_into_document(
    input: &str,
    doc: &mut Document,
    html_id: NodeId,
    head_id: NodeId,
    body_id: NodeId,
    fragment_mode: bool,
    scripting: bool,
) {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut open_stack: Vec<(NodeId, String)> = if fragment_mode {
        vec![(html_id, String::from("fragment"))]
    } else {
        vec![(html_id, String::from("html")), (body_id, String::from("body"))]
    };
    let mut in_head = false;
    let mut seen_html_open = false;
    let mut seen_body_open = false;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // Comment
            if bytes[i..].starts_with(b"<!--") {
                if let Some(end) = find_bytes(&bytes[i + 4..], b"-->") {
                    let c_txt = String::from_utf8_lossy(&bytes[i + 4..i + 4 + end]).into_owned();
                    let cid = doc.create_comment(c_txt);
                    let parent = current_parent(&open_stack, in_head, head_id, body_id);
                    doc.append_child(parent, cid);
                    i += 4 + end + 3;
                    continue;
                }
            }
            // Doctype or declaration
            if bytes[i..].starts_with(b"<!") || bytes[i..].starts_with(b"<?") {
                if let Some(gt) = bytes[i..].iter().position(|&b| b == b'>') {
                    i += gt + 1;
                    continue;
                }
            }
            // Closing tag
            if i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                let name_start = i + 2;
                let mut j = name_start;
                while j < bytes.len() && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' {
                    j += 1;
                }
                let tag = String::from_utf8_lossy(&bytes[name_start..j]).to_ascii_lowercase();
                if let Some(gt) = bytes[j..].iter().position(|&b| b == b'>') {
                    i = j + gt + 1;
                } else {
                    i = bytes.len();
                }
                if !fragment_mode && (tag == "html" || tag == "body") {
                    continue;
                }
                if tag == "head" {
                    in_head = false;
                    while open_stack.last().is_some_and(|(_, t)| t == "head") {
                        open_stack.pop();
                    }
                    continue;
                }
                if let Some(pos) = open_stack.iter().rposition(|(_, t)| t == &tag) {
                    if pos > 0 || fragment_mode {
                        open_stack.truncate(pos);
                    }
                }
                continue;
            }

            // Opening tag
            if i + 1 < bytes.len() && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_') {
                let (tag_raw, attrs, self_closing, next_i) = parse_start_tag(input, i);
                i = next_i;
                let tag = tag_raw.to_ascii_lowercase();

                if !fragment_mode {
                    if tag == "html" {
                        if !seen_html_open {
                            seen_html_open = true;
                            if let Some(el) = doc.element_mut(html_id) {
                                for (k, v) in attrs {
                                    el.set_attr(&k, &v);
                                }
                            }
                        }
                        continue;
                    }
                    if tag == "head" {
                        in_head = true;
                        if let Some(el) = doc.element_mut(head_id) {
                            for (k, v) in attrs {
                                el.set_attr(&k, &v);
                            }
                        }
                        continue;
                    }
                    if tag == "body" {
                        in_head = false;
                        if !seen_body_open {
                            seen_body_open = true;
                            if let Some(el) = doc.element_mut(body_id) {
                                for (k, v) in attrs {
                                    el.set_attr(&k, &v);
                                }
                            }
                        }
                        open_stack.truncate(1);
                        open_stack.push((body_id, String::from("body")));
                        continue;
                    }
                }

                // Implicit closing heuristics for common HTML5 tags
                if is_block_tag(&tag) {
                    if let Some(p_pos) = open_stack.iter().rposition(|(_, t)| t == "p") {
                        if !open_stack[p_pos..].iter().any(|(_, t)| is_scope_boundary(t)) {
                            open_stack.truncate(p_pos);
                        }
                    }
                }
                if tag == "li" {
                    if let Some(pos) = open_stack.iter().rposition(|(_, t)| t == "li") {
                        if !open_stack[pos + 1..].iter().any(|(_, t)| t == "ul" || t == "ol") {
                            open_stack.truncate(pos);
                        }
                    }
                } else if tag == "tr" {
                    if let Some(pos) = open_stack.iter().rposition(|(_, t)| t == "tr") {
                        if !open_stack[pos + 1..].iter().any(|(_, t)| t == "table") {
                            open_stack.truncate(pos);
                        }
                    }
                } else if tag == "td" || tag == "th" {
                    if let Some(pos) = open_stack.iter().rposition(|(_, t)| t == "td" || t == "th") {
                        if !open_stack[pos + 1..].iter().any(|(_, t)| t == "tr" || t == "table") {
                            open_stack.truncate(pos);
                        }
                    }
                } else if tag == "option" {
                    if let Some(pos) = open_stack.iter().rposition(|(_, t)| t == "option") {
                        open_stack.truncate(pos);
                    }
                }

                let target_head = !fragment_mode
                    && (in_head || matches!(tag.as_str(), "meta" | "link" | "title" | "base"))
                    && !seen_body_open;

                let el_id = doc.create_element(&tag, attrs);
                let parent = if target_head {
                    head_id
                } else {
                    current_parent(&open_stack, in_head, head_id, body_id)
                };
                doc.append_child(parent, el_id);

                // Inline <svg>: preserve full raw SVG text in a child comment/raw node or full subtree
                if tag == "svg" && !self_closing {
                    open_stack.push((el_id, tag));
                    continue;
                }

                if is_raw_text_element(&tag, scripting) && !self_closing {
                    let close_pat = format!("</{tag}");
                    let rest = &input[i..];
                    let end_rel = find_ascii_case_insensitive(rest, &close_pat);
                    let (raw_text, advance) = match end_rel {
                        Some(rel) => {
                            let after_close = &rest[rel + close_pat.len()..];
                            let gt_off = after_close.find('>').map(|g| g + 1).unwrap_or(0);
                            (&rest[..rel], rel + close_pat.len() + gt_off)
                        }
                        None => (rest, rest.len()),
                    };
                    let decoded = if tag == "textarea" || tag == "title" {
                        decode_entities(raw_text)
                    } else {
                        raw_text.to_string()
                    };
                    if !decoded.is_empty() && tag != "noscript" {
                        let tn = doc.create_text(decoded);
                        doc.append_child(el_id, tn);
                    }
                    i += advance;
                    continue;
                }

                if !self_closing && !is_void_element(&tag) {
                    open_stack.push((el_id, tag));
                }
                continue;
            }
        }

        // Text run: scan raw bytes for ASCII '<' (0x3C) so multi-byte UTF-8 boundaries are never violated.
        let ch_len = input[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        let next_lt = bytes[i + ch_len..]
            .iter()
            .position(|&b| b == b'<')
            .map(|p| i + ch_len + p)
            .unwrap_or(bytes.len());
        let raw_slice = &input[i..next_lt];
        i = next_lt;
        let text = decode_entities(raw_slice);
        if !text.is_empty() {
            let parent = current_parent(&open_stack, in_head, head_id, body_id);
            // Coalesce adjacent text nodes for cleaner DOM.
            let last_is_text = doc
                .get(parent)
                .last_child
                .is_some_and(|c| matches!(doc.get(c).kind, NodeKind::Text(_)));
            if last_is_text {
                if let Some(last) = doc.get(parent).last_child {
                    if let NodeKind::Text(ref mut prev) = doc.nodes[last.0].kind {
                        prev.push_str(&text);
                    }
                }
            } else {
                let tn = doc.create_text(text);
                doc.append_child(parent, tn);
            }
        }
    }
}

fn current_parent(
    open_stack: &[(NodeId, String)],
    in_head: bool,
    head_id: NodeId,
    body_id: NodeId,
) -> NodeId {
    if in_head {
        return head_id;
    }
    open_stack.last().map(|(id, _)| *id).unwrap_or(body_id)
}

fn parse_start_tag(input: &str, start_lt: usize) -> (String, Vec<(String, String)>, bool, usize) {
    let bytes = input.as_bytes();
    let mut i = start_lt + 1;
    let name_start = i;
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && bytes[i] != b'>'
        && bytes[i] != b'/'
    {
        i += 1;
    }
    let tag = input[name_start..i].to_string();
    let mut attrs = Vec::new();
    let mut self_closing = false;

    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'>' {
            i += 1;
            break;
        }
        if bytes[i] == b'/' {
            i += 1;
            if i < bytes.len() && bytes[i] == b'>' {
                self_closing = true;
                i += 1;
                break;
            }
            continue;
        }
        let k_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let key = input[k_start..i].to_string();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                val = decode_entities(&input[v_start..i]);
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                val = decode_entities(&input[v_start..i]);
            }
        }
        if !key.is_empty() {
            attrs.push((key, val));
        }
    }

    (tag, attrs, self_closing, i)
}

fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address" | "article" | "aside" | "blockquote" | "details" | "dialog" | "dd" | "div"
            | "dl" | "dt" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1"
            | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hgroup" | "hr" | "li" | "main"
            | "nav" | "ol" | "p" | "pre" | "section" | "table" | "ul"
    )
}

fn is_scope_boundary(tag: &str) -> bool {
    matches!(tag, "html" | "body" | "table" | "td" | "th" | "button")
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn find_ascii_case_insensitive(hay: &str, needle: &str) -> Option<usize> {
    let hb = hay.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return Some(0);
    }
    hb.windows(nb.len())
        .position(|w| w.eq_ignore_ascii_case(nb))
}

pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = bytes[i + 1..bytes.len().min(i + 16)].iter().position(|&b| b == b';') {
                let ent = &s[i + 1..i + 1 + semi_rel];
                if let Some(decoded) = resolve_entity(ent) {
                    out.push_str(&decoded);
                    i += 2 + semi_rel;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn resolve_entity(ent: &str) -> Option<String> {
    if let Some(num) = ent.strip_prefix('#') {
        let cp = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        return char::from_u32(cp).map(|c| c.to_string());
    }
    let s = match ent {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{00A0}",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "bull" => "•",
        "middot" => "·",
        "laquo" => "«",
        "raquo" => "»",
        "lsaquo" => "‹",
        "rsaquo" => "›",
        "times" => "×",
        "divide" => "÷",
        "plusmn" => "±",
        "larr" => "←",
        "rarr" => "→",
        "uarr" => "↑",
        "darr" => "↓",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "sect" => "§",
        _ => return None,
    };
    Some(s.to_string())
}
