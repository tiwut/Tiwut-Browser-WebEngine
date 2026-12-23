#[derive(Debug, Clone)]
pub enum Binding {
    Ident(String),
    Array(Vec<(Binding, bool)>), // (binding, is_rest)
    Object(Vec<(String, String, Option<Expr>)>), // (key, local, default)
}

#[derive(Debug, Clone)]
pub struct Param {
    pub binding: Binding,
    pub default: Option<Expr>,
    pub rest: bool,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Block(Vec<Stmt>),
    VarDecl { kind: VarKind, binding: Binding, init: Option<Expr> },
    Expr(Expr),
    If { cond: Expr, then_b: Box<Stmt>, else_b: Option<Box<Stmt>> },
    While { cond: Expr, body: Box<Stmt> },
    DoWhile { body: Box<Stmt>, cond: Expr },
    For { init: Option<Box<Stmt>>, cond: Option<Expr>, step: Option<Expr>, body: Box<Stmt> },
    ForOf { binding: Binding, iter: Expr, body: Box<Stmt> },
    ForIn { name: String, obj: Expr, body: Box<Stmt> },
    Switch { expr: Expr, cases: Vec<(Option<Expr>, Vec<Stmt>)> },
    FunctionDecl { name: String, params: Vec<Param>, body: Vec<Stmt> },
    ClassDecl { name: String, methods: Vec<(String, Vec<Param>, Vec<Stmt>)> },
    Return(Option<Expr>),
    Break,
    Continue,
    Throw(Expr),
    Try { try_b: Vec<Stmt>, catch_var: Option<String>, catch_b: Vec<Stmt>, finally_b: Vec<Stmt> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    Let,
    Const,
    Var,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Number(f64),
    String(String),
    Regex(String, String),
    Bool(bool),
    Null,
    Undefined,
    This,
    Ident(String),
    Template(Vec<TemplatePart>),
    Array(Vec<ArrayItem>),
    Object(Vec<ObjectProp>),
    Function { params: Vec<Param>, body: Vec<Stmt> },
    ClassExpr { methods: Vec<(String, Vec<Param>, Vec<Stmt>)> },
    Unary { op: UnaryOp, expr: Box<Expr> },
    Update { op: UpdateOp, prefix: bool, target: Box<Expr> },
    Binary { op: BinOp, left: Box<Expr>, right: Box<Expr> },
    Comma(Box<Expr>, Box<Expr>),
    Assign { op: AssignOp, target: Box<Expr>, val: Box<Expr> },
    Ternary { cond: Box<Expr>, then_e: Box<Expr>, else_e: Box<Expr> },
    Member { obj: Box<Expr>, prop: String, optional: bool },
    Index { obj: Box<Expr>, idx: Box<Expr>, optional: bool },
    Call { callee: Box<Expr>, args: Vec<CallArg> },
    New { callee: Box<Expr>, args: Vec<CallArg> },
}

#[derive(Debug, Clone)]
pub enum TemplatePart {
    Lit(String),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub enum ArrayItem {
    Elem(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum ObjectProp {
    KV(String, Expr),
    Computed(Expr, Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum CallArg {
    Expr(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    Not,
    BitNot,
    Typeof,
    Delete,
    Void,
    Await,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOp {
    Inc,
    Dec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
    And,
    Or,
    Nullish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    StrictEq,
    Ne,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Nullish,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
    In,
    Instanceof,
}
