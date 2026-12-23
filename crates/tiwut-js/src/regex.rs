//! Pure-Rust bounded backtracking RegExp engine for JS regex literals and String methods.

#[derive(Debug, Clone)]
pub struct RegexMatch {
    pub start: usize, // char index
    pub end: usize,   // char index
    pub matched: String,
    pub groups: Vec<Option<String>>,
}

#[derive(Debug, Clone)]
enum Node {
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Group(usize, Vec<Node>),      // capture index + body (single-branch or multi via Alt)
    NonCap(Vec<Node>),            // (?:...)
    Lookahead(bool, Vec<Node>),   // positive=true (?=...), negative=false (?!...)
    Repeat {
        atom: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
    StartAnchor,
    EndAnchor,
    WordBoundary(bool), // true = \b, false = \B
    AnyChar,
    Char(char),
    Class(CharClass),
}

#[derive(Debug, Clone)]
struct CharClass {
    negated: bool,
    ranges: Vec<(char, char)>,
    shorthands: Vec<Shorthand>,
}

#[derive(Debug, Clone, Copy)]
enum Shorthand {
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
}

impl CharClass {
    fn matches(&self, c: char, ignore_case: bool) -> bool {
        let mut hit = false;
        let cl = if ignore_case { c.to_ascii_lowercase() } else { c };
        for &(a, b) in &self.ranges {
            let (al, bl) = if ignore_case {
                (a.to_ascii_lowercase(), b.to_ascii_lowercase())
            } else {
                (a, b)
            };
            if cl >= al && cl <= bl {
                hit = true;
                break;
            }
        }
        if !hit {
            for s in &self.shorthands {
                let m = match s {
                    Shorthand::Digit => c.is_ascii_digit(),
                    Shorthand::NonDigit => !c.is_ascii_digit(),
                    Shorthand::Word => c.is_ascii_alphanumeric() || c == '_',
                    Shorthand::NonWord => !(c.is_ascii_alphanumeric() || c == '_'),
                    Shorthand::Space => c.is_whitespace(),
                    Shorthand::NonSpace => !c.is_whitespace(),
                };
                if m {
                    hit = true;
                    break;
                }
            }
        }
        if self.negated { !hit } else { hit }
    }
}

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    cap_count: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn parse_alt(&mut self) -> Vec<Node> {
        let mut branches = vec![self.parse_seq()];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_seq());
        }
        if branches.len() == 1 {
            branches.pop().unwrap()
        } else {
            vec![Node::Alt(branches.into_iter().map(Node::Seq).collect())]
        }
    }

    fn parse_seq(&mut self) -> Vec<Node> {
        let mut out = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            let atom = self.parse_atom();
            let node = self.parse_quantifier(atom);
            out.push(node);
        }
        out
    }

    fn parse_atom(&mut self) -> Node {
        let Some(ch) = self.peek() else {
            return Node::Seq(Vec::new());
        };
        self.pos += 1;
        match ch {
            '^' => Node::StartAnchor,
            '$' => Node::EndAnchor,
            '.' => Node::AnyChar,
            '[' => self.parse_class(),
            '(' => {
                if self.chars.get(self.pos) == Some(&'?') {
                    let kind = self.chars.get(self.pos + 1).copied();
                    match kind {
                        Some(':') => {
                            self.pos += 2;
                            let body = self.parse_alt();
                            if self.peek() == Some(')') {
                                self.pos += 1;
                            }
                            Node::NonCap(body)
                        }
                        Some('=') => {
                            self.pos += 2;
                            let body = self.parse_alt();
                            if self.peek() == Some(')') {
                                self.pos += 1;
                            }
                            Node::Lookahead(true, body)
                        }
                        Some('!') => {
                            self.pos += 2;
                            let body = self.parse_alt();
                            if self.peek() == Some(')') {
                                self.pos += 1;
                            }
                            Node::Lookahead(false, body)
                        }
                        _ => {
                            let idx = self.cap_count;
                            self.cap_count += 1;
                            let body = self.parse_alt();
                            if self.peek() == Some(')') {
                                self.pos += 1;
                            }
                            Node::Group(idx, body)
                        }
                    }
                } else {
                    let idx = self.cap_count;
                    self.cap_count += 1;
                    let body = self.parse_alt();
                    if self.peek() == Some(')') {
                        self.pos += 1;
                    }
                    Node::Group(idx, body)
                }
            }
            '\\' => self.parse_escape_node(),
            other => Node::Char(other),
        }
    }

    fn parse_escape_node(&mut self) -> Node {
        let Some(c) = self.peek() else {
            return Node::Char('\\');
        };
        self.pos += 1;
        let single = |sh: Shorthand| {
            Node::Class(CharClass {
                negated: false,
                ranges: Vec::new(),
                shorthands: vec![sh],
            })
        };
        match c {
            'd' => single(Shorthand::Digit),
            'D' => single(Shorthand::NonDigit),
            'w' => single(Shorthand::Word),
            'W' => single(Shorthand::NonWord),
            's' => single(Shorthand::Space),
            'S' => single(Shorthand::NonSpace),
            'b' => Node::WordBoundary(true),
            'B' => Node::WordBoundary(false),
            'n' => Node::Char('\n'),
            'r' => Node::Char('\r'),
            't' => Node::Char('\t'),
            'x' => Node::Char(self.read_hex(2).unwrap_or('x')),
            'u' => Node::Char(self.read_hex(4).unwrap_or('u')),
            other => Node::Char(other),
        }
    }

    fn read_hex(&mut self, n: usize) -> Option<char> {
        if self.pos + n <= self.chars.len() {
            let s: String = self.chars[self.pos..self.pos + n].iter().collect();
            if let Ok(cp) = u32::from_str_radix(&s, 16) {
                self.pos += n;
                return char::from_u32(cp);
            }
        }
        None
    }

    fn parse_class(&mut self) -> Node {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        let mut shorthands = Vec::new();
        let mut prev: Option<char> = None;
        let mut pending_range = false;
        while let Some(ch) = self.peek() {
            if ch == ']' && !(prev.is_none() && ranges.is_empty() && shorthands.is_empty()) {
                self.pos += 1;
                break;
            }
            self.pos += 1;
            if ch == '\\' {
                if let Some(ec) = self.peek() {
                    self.pos += 1;
                    match ec {
                        'd' => shorthands.push(Shorthand::Digit),
                        'D' => shorthands.push(Shorthand::NonDigit),
                        'w' => shorthands.push(Shorthand::Word),
                        'W' => shorthands.push(Shorthand::NonWord),
                        's' => shorthands.push(Shorthand::Space),
                        'S' => shorthands.push(Shorthand::NonSpace),
                        _ => {
                            let val = match ec {
                                'n' => '\n',
                                'r' => '\r',
                                't' => '\t',
                                'x' => self.read_hex(2).unwrap_or('x'),
                                'u' => self.read_hex(4).unwrap_or('u'),
                                o => o,
                            };
                            if pending_range {
                                if let Some(p) = prev.take() {
                                    ranges.push((p.min(val), p.max(val)));
                                }
                                pending_range = false;
                            } else {
                                if let Some(p) = prev.take() {
                                    ranges.push((p, p));
                                }
                                prev = Some(val);
                            }
                        }
                    }
                }
                continue;
            }
            if ch == '-' && prev.is_some() && self.peek() != Some(']') {
                pending_range = true;
                continue;
            }
            if pending_range {
                if let Some(p) = prev.take() {
                    ranges.push((p.min(ch), p.max(ch)));
                }
                pending_range = false;
            } else {
                if let Some(p) = prev.take() {
                    ranges.push((p, p));
                }
                prev = Some(ch);
            }
        }
        if let Some(p) = prev {
            ranges.push((p, p));
        }
        if pending_range {
            ranges.push(('-', '-'));
        }
        Node::Class(CharClass {
            negated,
            ranges,
            shorthands,
        })
    }

    fn parse_quantifier(&mut self, atom: Node) -> Node {
        if matches!(atom, Node::StartAnchor | Node::EndAnchor | Node::WordBoundary(_)) {
            return atom;
        }
        let (min, max) = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => {
                let save = self.pos;
                self.pos += 1;
                if let Some((mn, mx)) = self.try_parse_braces() {
                    (mn, mx)
                } else {
                    self.pos = save;
                    return atom;
                }
            }
            _ => return atom,
        };
        let greedy = if self.peek() == Some('?') {
            self.pos += 1;
            false
        } else {
            true
        };
        Node::Repeat {
            atom: Box::new(atom),
            min,
            max,
            greedy,
        }
    }

    fn try_parse_braces(&mut self) -> Option<(usize, Option<usize>)> {
        let mut s = String::new();
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            s.push(self.peek().unwrap());
            self.pos += 1;
        }
        let min = s.parse::<usize>().ok()?;
        let max = if self.peek() == Some(',') {
            self.pos += 1;
            if self.peek() == Some('}') {
                None
            } else {
                let mut s2 = String::new();
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    s2.push(self.peek().unwrap());
                    self.pos += 1;
                }
                Some(s2.parse::<usize>().ok()?)
            }
        } else {
            Some(min)
        };
        if self.peek() == Some('}') {
            self.pos += 1;
            Some((min, max))
        } else {
            None
        }
    }
}

struct ExecCtx<'a> {
    input: &'a [char],
    ignore_case: bool,
    multiline: bool,
    dot_all: bool,
    steps: usize,
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn match_seq(
    ctx: &mut ExecCtx<'_>,
    nodes: &[Node],
    pos: usize,
    caps: &mut Vec<Option<(usize, usize)>>,
) -> Option<usize> {
    if ctx.steps > 50_000 {
        return None;
    }
    ctx.steps += 1;
    let Some((first, rest)) = nodes.split_first() else {
        return Some(pos);
    };
    match first {
        Node::Seq(sub) => {
            let mut combined = sub.clone();
            combined.extend_from_slice(rest);
            match_seq(ctx, &combined, pos, caps)
        }
        Node::StartAnchor => {
            let ok = pos == 0 || (ctx.multiline && ctx.input.get(pos - 1) == Some(&'\n'));
            if ok { match_seq(ctx, rest, pos, caps) } else { None }
        }
        Node::EndAnchor => {
            let ok = pos == ctx.input.len() || (ctx.multiline && ctx.input.get(pos) == Some(&'\n'));
            if ok { match_seq(ctx, rest, pos, caps) } else { None }
        }
        Node::WordBoundary(want) => {
            let prev_w = pos > 0 && ctx.input.get(pos - 1).is_some_and(|&c| is_word(c));
            let next_w = ctx.input.get(pos).is_some_and(|&c| is_word(c));
            if (prev_w != next_w) == *want {
                match_seq(ctx, rest, pos, caps)
            } else {
                None
            }
        }
        Node::AnyChar => {
            let &c = ctx.input.get(pos)?;
            if !ctx.dot_all && (c == '\n' || c == '\r') {
                return None;
            }
            match_seq(ctx, rest, pos + 1, caps)
        }
        Node::Char(target) => {
            let &c = ctx.input.get(pos)?;
            let eq = if ctx.ignore_case {
                c.to_ascii_lowercase() == target.to_ascii_lowercase()
            } else {
                c == *target
            };
            if eq { match_seq(ctx, rest, pos + 1, caps) } else { None }
        }
        Node::Class(cc) => {
            let &c = ctx.input.get(pos)?;
            if cc.matches(c, ctx.ignore_case) {
                match_seq(ctx, rest, pos + 1, caps)
            } else {
                None
            }
        }
        Node::Alt(branches) => {
            for b in branches {
                let mut saved = caps.clone();
                let mut seq = vec![b.clone()];
                seq.extend_from_slice(rest);
                if let Some(end) = match_seq(ctx, &seq, pos, &mut saved) {
                    *caps = saved;
                    return Some(end);
                }
            }
            None
        }
        Node::NonCap(body) => {
            let mut seq = body.clone();
            seq.extend_from_slice(rest);
            match_seq(ctx, &seq, pos, caps)
        }
        Node::Group(cap_idx, body) => {
            // Try matching group body, then continuing `rest`. Note we wrap by trying body endings if greedy repeats sit inside body;
            // using continuation for simple groups covers Alt & Seq accurately.
            let mut body_saved = caps.clone();
            if let Some(mid) = match_seq(ctx, body, pos, &mut body_saved) {
                if *cap_idx < body_saved.len() {
                    body_saved[*cap_idx] = Some((pos, mid));
                }
                if let Some(end) = match_seq(ctx, rest, mid, &mut body_saved) {
                    *caps = body_saved;
                    return Some(end);
                }
            }
            None
        }
        Node::Lookahead(pos_la, body) => {
            let mut la_caps = caps.clone();
            let matched = match_seq(ctx, body, pos, &mut la_caps).is_some();
            if matched == *pos_la {
                match_seq(ctx, rest, pos, caps)
            } else {
                None
            }
        }
        Node::Repeat { atom, min, max, greedy } => {
            match_repeat(ctx, atom, *min, *max, *greedy, rest, pos, 0, caps)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn match_repeat(
    ctx: &mut ExecCtx<'_>,
    atom: &Node,
    min: usize,
    max: Option<usize>,
    greedy: bool,
    rest: &[Node],
    pos: usize,
    count: usize,
    caps: &mut Vec<Option<(usize, usize)>>,
) -> Option<usize> {
    if ctx.steps > 50_000 {
        return None;
    }
    if !greedy && count >= min {
        let mut saved = caps.clone();
        if let Some(end) = match_seq(ctx, rest, pos, &mut saved) {
            *caps = saved;
            return Some(end);
        }
    }
    if max.is_none_or(|mx| count < mx) {
        let mut saved = caps.clone();
        let one = [atom.clone()];
        if let Some(next_pos) = match_seq(ctx, &one, pos, &mut saved) {
            if next_pos > pos || count < min {
                if let Some(end) = match_repeat(ctx, atom, min, max, greedy, rest, next_pos, count + 1, &mut saved) {
                    *caps = saved;
                    return Some(end);
                }
            }
        }
    }
    if greedy && count >= min {
        let mut saved = caps.clone();
        if let Some(end) = match_seq(ctx, rest, pos, &mut saved) {
            *caps = saved;
            return Some(end);
        }
    }
    None
}

pub fn regex_exec(pattern: &str, flags: &str, input: &str, start_char: usize) -> Option<RegexMatch> {
    let pchars: Vec<char> = pattern.chars().collect();
    let mut parser = Parser {
        chars: &pchars,
        pos: 0,
        cap_count: 0,
    };
    let nodes = parser.parse_alt();
    let ichars: Vec<char> = input.chars().collect();
    let ignore_case = flags.contains('i');
    let multiline = flags.contains('m');
    let dot_all = flags.contains('s');

    let mut ctx = ExecCtx {
        input: &ichars,
        ignore_case,
        multiline,
        dot_all,
        steps: 0,
    };
    for s in start_char..=ichars.len() {
        let mut caps = vec![None; parser.cap_count];
        ctx.steps = 0;
        if let Some(end) = match_seq(&mut ctx, &nodes, s, &mut caps) {
            let matched: String = ichars[s..end].iter().collect();
            let groups = caps
                .into_iter()
                .map(|opt| opt.map(|(a, b)| ichars[a..b].iter().collect()))
                .collect();
            return Some(RegexMatch {
                start: s,
                end,
                matched,
                groups,
            });
        }
    }
    None
}

pub fn regex_test(pattern: &str, flags: &str, input: &str) -> bool {
    regex_exec(pattern, flags, input, 0).is_some()
}

pub fn regex_find_all(pattern: &str, flags: &str, input: &str) -> Vec<RegexMatch> {
    let mut out = Vec::new();
    let char_len = input.chars().count();
    let mut pos = 0usize;
    let global = flags.contains('g');
    while pos <= char_len {
        let Some(m) = regex_exec(pattern, flags, input, pos) else {
            break;
        };
        let next_pos = if m.end > m.start { m.end } else { m.start + 1 };
        out.push(m);
        if !global {
            break;
        }
        pos = next_pos;
    }
    out
}

pub fn expand_replacement(
    tmpl: &str,
    matched: &str,
    groups: &[Option<String>],
    before: &str,
    after: &str,
) -> String {
    let mut out = String::with_capacity(tmpl.len());
    let chars: Vec<char> = tmpl.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            match chars[i + 1] {
                '$' => {
                    out.push('$');
                    i += 2;
                    continue;
                }
                '&' => {
                    out.push_str(matched);
                    i += 2;
                    continue;
                }
                '`' => {
                    out.push_str(before);
                    i += 2;
                    continue;
                }
                '\'' => {
                    out.push_str(after);
                    i += 2;
                    continue;
                }
                d if d.is_ascii_digit() => {
                    let mut n = (d as u8 - b'0') as usize;
                    let mut adv = 2;
                    if i + 2 < chars.len() && chars[i + 2].is_ascii_digit() {
                        let two = n * 10 + (chars[i + 2] as u8 - b'0') as usize;
                        if two >= 1 && two <= groups.len() {
                            n = two;
                            adv = 3;
                        }
                    }
                    if n >= 1 && n <= groups.len() {
                        if let Some(Some(g)) = groups.get(n - 1) {
                            out.push_str(g);
                        }
                        i += adv;
                        continue;
                    }
                }
                _ => {}
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
