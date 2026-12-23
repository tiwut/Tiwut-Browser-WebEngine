use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub usize);

#[derive(Debug, Clone)]
pub struct ElementData {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub id: Option<String>,
    pub classes: Vec<String>,
}

impl ElementData {
    pub fn new(tag: String, attrs: Vec<(String, String)>) -> Self {
        let mut el = Self {
            tag,
            attrs: Vec::new(),
            id: None,
            classes: Vec::new(),
        };
        for (k, v) in attrs {
            el.set_attr(&k, &v);
        }
        el
    }

    pub fn get_attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn set_attr(&mut self, name: &str, value: &str) {
        let key = name.to_ascii_lowercase();
        if key == "id" {
            self.id = if value.is_empty() { None } else { Some(value.to_string()) };
        } else if key == "class" {
            self.classes = value.split_whitespace().map(|s| s.to_string()).collect();
        }
        if let Some((_, existing)) = self.attrs.iter_mut().find(|(k, _)| k == &key) {
            *existing = value.to_string();
        } else {
            self.attrs.push((key, value.to_string()));
        }
    }

    pub fn remove_attr(&mut self, name: &str) {
        let key = name.to_ascii_lowercase();
        if key == "id" {
            self.id = None;
        } else if key == "class" {
            self.classes.clear();
        }
        self.attrs.retain(|(k, _)| k != &key);
    }

    pub fn has_class(&self, cls: &str) -> bool {
        self.classes.iter().any(|c| c == cls)
    }

    /// Best image source attribute for `<img>` elements (handles lazy `data-src` over 1x1 placeholders and `srcset`).
    pub fn effective_img_src(&self) -> Option<&str> {
        let src = self
            .get_attr("src")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let lazy = ["data-src", "data-lazy-src", "data-original", "data-url"]
            .into_iter()
            .find_map(|a| self.get_attr(a).map(str::trim).filter(|s| !s.is_empty()));
        let srcset_first = self
            .get_attr("srcset")
            .or_else(|| self.get_attr("data-srcset"))
            .and_then(|ss| ss.split(',').next())
            .and_then(|item| item.split_whitespace().next())
            .filter(|s| !s.is_empty());

        let is_tiny_placeholder = src.is_some_and(|s| s.starts_with("data:image/") && s.len() < 256);
        if src.is_none() || is_tiny_placeholder {
            lazy.or(srcset_first).or(src)
        } else {
            src.or(lazy).or(srcset_first)
        }
    }

    /// Image URL carried by non-`<img>` elements such as Bing `.rms_iac[data-src]`.
    pub fn block_media_src(&self) -> Option<&str> {
        let ds = self
            .get_attr("data-src")
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        if self.has_class("rms_iac") || ds.starts_with("data:image/") {
            return Some(ds);
        }
        let lower = ds.split(['?', '#']).next().unwrap_or(ds).to_ascii_lowercase();
        if [".svg", ".png", ".jpg", ".jpeg", ".webp", ".gif", ".ico"]
            .iter()
            .any(|ext| lower.ends_with(ext))
        {
            Some(ds)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub enum NodeKind {
    Document,
    Element(ElementData),
    Text(String),
    Comment(String),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub prev_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
}

#[derive(Debug, Clone)]
pub struct Document {
    pub nodes: Vec<Node>,
    pub root: NodeId,
    pub hovered: Option<NodeId>,
    pub focused: Option<NodeId>,
    pub active: Option<NodeId>,
    pub input_values: HashMap<NodeId, String>,
    pub checked_nodes: HashMap<NodeId, bool>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let root_node = Node {
            id: NodeId(0),
            kind: NodeKind::Document,
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
        };
        Self {
            nodes: vec![root_node],
            root: NodeId(0),
            hovered: None,
            focused: None,
            active: None,
            input_values: HashMap::new(),
            checked_nodes: HashMap::new(),
        }
    }

    pub fn create_element(&mut self, tag: &str, attrs: Vec<(String, String)>) -> NodeId {
        let id = NodeId(self.nodes.len());
        let el = ElementData::new(tag.to_ascii_lowercase(), attrs);
        self.nodes.push(Node {
            id,
            kind: NodeKind::Element(el),
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
        });
        id
    }

    pub fn create_text(&mut self, text: String) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node {
            id,
            kind: NodeKind::Text(text),
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
        });
        id
    }

    pub fn create_comment(&mut self, text: String) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node {
            id,
            kind: NodeKind::Comment(text),
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
        });
        id
    }

    pub fn detach(&mut self, child: NodeId) {
        let Some(parent) = self.nodes.get(child.0).and_then(|n| n.parent) else {
            return;
        };
        let prev = self.nodes[child.0].prev_sibling;
        let next = self.nodes[child.0].next_sibling;
        if let Some(p) = prev {
            self.nodes[p.0].next_sibling = next;
        } else {
            self.nodes[parent.0].first_child = next;
        }
        if let Some(nx) = next {
            self.nodes[nx.0].prev_sibling = prev;
        } else {
            self.nodes[parent.0].last_child = prev;
        }
        self.nodes[child.0].parent = None;
        self.nodes[child.0].prev_sibling = None;
        self.nodes[child.0].next_sibling = None;
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        if parent == child {
            return;
        }
        self.detach(child);
        let old_last = self.nodes[parent.0].last_child;
        self.nodes[child.0].parent = Some(parent);
        self.nodes[child.0].prev_sibling = old_last;
        self.nodes[child.0].next_sibling = None;
        if let Some(last) = old_last {
            self.nodes[last.0].next_sibling = Some(child);
        } else {
            self.nodes[parent.0].first_child = Some(child);
        }
        self.nodes[parent.0].last_child = Some(child);
    }

    pub fn insert_before(&mut self, parent: NodeId, new_child: NodeId, ref_child: NodeId) {
        if self.nodes[ref_child.0].parent != Some(parent) {
            self.append_child(parent, new_child);
            return;
        }
        self.detach(new_child);
        let prev = self.nodes[ref_child.0].prev_sibling;
        self.nodes[new_child.0].parent = Some(parent);
        self.nodes[new_child.0].prev_sibling = prev;
        self.nodes[new_child.0].next_sibling = Some(ref_child);
        if let Some(p) = prev {
            self.nodes[p.0].next_sibling = Some(new_child);
        } else {
            self.nodes[parent.0].first_child = Some(new_child);
        }
        self.nodes[ref_child.0].prev_sibling = Some(new_child);
    }

    #[inline]
    pub fn get(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    #[inline]
    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match &self.nodes.get(id.0)?.kind {
            NodeKind::Element(e) => Some(e),
            _ => None,
        }
    }

    #[inline]
    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut ElementData> {
        match &mut self.nodes.get_mut(id.0)?.kind {
            NodeKind::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut cur = self.nodes.get(id.0).and_then(|n| n.first_child);
        while let Some(c) = cur {
            out.push(c);
            cur = self.nodes[c.0].next_sibling;
        }
        out
    }

    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out);
        out
    }

    pub fn collect_text(&self, id: NodeId, out: &mut String) {
        match &self.nodes[id.0].kind {
            NodeKind::Text(t) => out.push_str(t),
            NodeKind::Element(_) | NodeKind::Document => {
                let mut cur = self.nodes[id.0].first_child;
                while let Some(c) = cur {
                    self.collect_text(c, out);
                    cur = self.nodes[c.0].next_sibling;
                }
            }
            NodeKind::Comment(_) => {}
        }
    }

    pub fn set_text_content(&mut self, id: NodeId, text: &str) {
        if let NodeKind::Text(t) = &mut self.nodes[id.0].kind {
            *t = text.to_string();
            return;
        }
        let children = self.children(id);
        for c in children {
            self.detach(c);
        }
        if !text.is_empty() {
            let tn = self.create_text(text.to_string());
            self.append_child(id, tn);
        }
    }

    pub fn find_by_tag(&self, tag: &str) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            if let NodeKind::Element(e) = &self.nodes[id.0].kind {
                if e.tag.eq_ignore_ascii_case(tag) {
                    out.push(id);
                }
            }
            let ch = self.children(id);
            for c in ch.into_iter().rev() {
                stack.push(c);
            }
        }
        out
    }

    pub fn find_by_id(&self, target_id: &str) -> Option<NodeId> {
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            if let NodeKind::Element(e) = &self.nodes[id.0].kind {
                if e.id.as_deref() == Some(target_id) {
                    return Some(id);
                }
            }
            let ch = self.children(id);
            for c in ch.into_iter().rev() {
                stack.push(c);
            }
        }
        None
    }

    pub fn document_element(&self) -> Option<NodeId> {
        self.children(self.root)
            .into_iter()
            .find(|&c| matches!(self.nodes[c.0].kind, NodeKind::Element(ref e) if e.tag == "html"))
            .or_else(|| {
                self.children(self.root)
                    .into_iter()
                    .find(|&c| matches!(self.nodes[c.0].kind, NodeKind::Element(_)))
            })
    }

    pub fn body(&self) -> Option<NodeId> {
        self.find_by_tag("body").into_iter().next().or_else(|| self.document_element())
    }

    pub fn head(&self) -> Option<NodeId> {
        self.find_by_tag("head").into_iter().next()
    }

    pub fn title(&self) -> String {
        if let Some(t) = self.find_by_tag("title").into_iter().next() {
            let txt = self.text_content(t).trim().to_string();
            if !txt.is_empty() {
                return txt;
            }
        }
        String::new()
    }

    pub fn serialize_outer_html(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.write_html(id, &mut out);
        out
    }

    pub fn serialize_inner_html(&self, id: NodeId) -> String {
        let mut out = String::new();
        for c in self.children(id) {
            self.write_html(c, &mut out);
        }
        out
    }

    fn write_html(&self, id: NodeId, out: &mut String) {
        match &self.nodes[id.0].kind {
            NodeKind::Document => {
                for c in self.children(id) {
                    self.write_html(c, out);
                }
            }
            NodeKind::Text(t) => out.push_str(t),
            NodeKind::Comment(c) => {
                out.push_str("<!--");
                out.push_str(c);
                out.push_str("-->");
            }
            NodeKind::Element(el) => {
                out.push('<');
                out.push_str(&el.tag);
                for (k, v) in &el.attrs {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    out.push_str(&v.replace('"', "&quot;"));
                    out.push('"');
                }
                out.push('>');
                if !crate::html::is_void_element(&el.tag) {
                    for c in self.children(id) {
                        self.write_html(c, out);
                    }
                    out.push_str("</");
                    out.push_str(&el.tag);
                    out.push('>');
                }
            }
        }
    }

    pub fn input_value(&self, id: NodeId) -> String {
        if let Some(v) = self.input_values.get(&id) {
            return v.clone();
        }
        if let Some(el) = self.element(id) {
            if el.tag == "textarea" {
                return self.text_content(id);
            }
            if el.tag == "select" {
                let opts = self.find_select_options(id);
                if let Some(sel) = opts.iter().find(|&&(o, _)| self.element(o).is_some_and(|oe| oe.get_attr("selected").is_some())) {
                    return sel.1.clone();
                }
                if let Some(first) = opts.first() {
                    return first.1.clone();
                }
                return String::new();
            }
            return el.get_attr("value").unwrap_or("").to_string();
        }
        String::new()
    }

    pub fn find_select_options(&self, select_id: NodeId) -> Vec<(NodeId, String)> {
        let mut out = Vec::new();
        let mut stack = self.children(select_id);
        stack.reverse();
        while let Some(cid) = stack.pop() {
            if let Some(el) = self.element(cid) {
                if el.tag == "option" {
                    let val = el
                        .get_attr("value")
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| self.text_content(cid).trim().to_string());
                    out.push((cid, val));
                    continue;
                }
            }
            let mut ch = self.children(cid);
            ch.reverse();
            stack.extend(ch);
        }
        out
    }

    pub fn is_checked(&self, id: NodeId) -> bool {
        if let Some(&b) = self.checked_nodes.get(&id) {
            return b;
        }
        self.element(id).is_some_and(|e| e.get_attr("checked").is_some())
    }
}

#[derive(Debug, Clone)]
pub struct FormSubmissionData {
    pub action: String,
    pub method: String,
    pub fields: Vec<(String, String)>,
}

pub fn find_form_for_element(doc: &Document, node: NodeId) -> Option<NodeId> {
    if let Some(el) = doc.element(node) {
        if el.tag == "form" {
            return Some(node);
        }
        if let Some(fid_attr) = el.get_attr("form") {
            if let Some(f) = doc.find_by_id(fid_attr) {
                if doc.element(f).is_some_and(|e| e.tag == "form") {
                    return Some(f);
                }
            }
        }
    }
    let mut cur = Some(node);
    while let Some(id) = cur {
        if doc.element(id).is_some_and(|e| e.tag == "form") {
            return Some(id);
        }
        cur = doc.get(id).parent;
    }
    None
}

pub fn collect_form_submission(
    doc: &Document,
    form_id: NodeId,
    submitter: Option<NodeId>,
) -> FormSubmissionData {
    let form_el = doc.element(form_id);
    let mut action = form_el.and_then(|e| e.get_attr("action")).unwrap_or("").to_string();
    let mut method = form_el
        .and_then(|e| e.get_attr("method"))
        .unwrap_or("GET")
        .to_ascii_uppercase();

    if let Some(sub) = submitter {
        if let Some(sel) = doc.element(sub) {
            if let Some(fa) = sel.get_attr("formaction") {
                action = fa.to_string();
            }
            if let Some(fm) = sel.get_attr("formmethod") {
                method = fm.to_ascii_uppercase();
            }
        }
    }
    if method != "POST" {
        method = "GET".to_string();
    }

    let mut fields = Vec::new();
    let mut stack = doc.children(form_id);
    stack.reverse();
    while let Some(cid) = stack.pop() {
        if let Some(el) = doc.element(cid) {
            if el.get_attr("disabled").is_some() {
                continue;
            }
            if matches!(el.tag.as_str(), "input" | "textarea" | "select" | "button") {
                let typ = el.get_attr("type").unwrap_or(if el.tag == "button" { "submit" } else { "text" }).to_ascii_lowercase();
                let is_submit_like = el.tag == "button" || matches!(typ.as_str(), "submit" | "button" | "reset" | "image");
                if is_submit_like {
                    if submitter != Some(cid) {
                        continue;
                    }
                }
                if el.tag == "input" && matches!(typ.as_str(), "checkbox" | "radio") && !doc.is_checked(cid) {
                    continue;
                }
                if let Some(name) = el.get_attr("name") {
                    if !name.is_empty() {
                        let val = if el.tag == "button" {
                            el.get_attr("value")
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| doc.text_content(cid))
                        } else {
                            doc.input_value(cid)
                        };
                        fields.push((name.to_string(), val));
                    }
                }
                if el.tag == "select" {
                    continue;
                }
            }
        }
        let mut ch = doc.children(cid);
        ch.reverse();
        stack.extend(ch);
    }

    FormSubmissionData {
        action,
        method,
        fields,
    }
}

pub fn encode_form_urlencoded(fields: &[(String, String)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        push_form_component(&mut out, k);
        out.push('=');
        push_form_component(&mut out, v);
    }
    out
}

fn push_form_component(out: &mut String, s: &str) {
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(*b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
}
