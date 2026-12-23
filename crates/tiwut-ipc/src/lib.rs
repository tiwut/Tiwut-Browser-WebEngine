use tiwut_platform::window::CursorKind;

#[derive(Debug, Clone)]
pub enum BrowserToRenderer {
    SetFramebuffer { width: u32, height: u32, scale: f32 },
    Navigate { req_id: u64, url: String },
    NavigateForm {
        req_id: u64,
        url: String,
        method: String,
        content_type: String,
        body: Vec<u8>,
    },
    ResourceResponse {
        req_id: u64,
        status: u16,
        final_url: String,
        content_type: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        is_tls: bool,
        tls_verified: bool,
    },
    ResourceError { req_id: u64, message: String },
    Resize { width: u32, height: u32, scale: f32 },
    MouseMove { x: f32, y: f32 },
    MouseDown { button: u8, x: f32, y: f32 },
    MouseUp { button: u8, x: f32, y: f32 },
    Scroll { dx: f32, dy: f32 },
    KeyDown { key_code: u32, shift: bool, ctrl: bool, cmd: bool },
    TextInput { text: String },
    SetTheme { dark_mode: bool },
    SetJsEnabled { enabled: bool },
    Reload,
    Tick,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum RendererToBrowser {
    Ready {
        pid: u32,
        sandbox_active: bool,
        sandbox_mechanism: String,
    },
    FrameReady {
        width: u32,
        height: u32,
        seq: u64,
    },
    RequestResource {
        req_id: u64,
        url: String,
        method: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        is_top_level: bool,
        initiator_origin: String,
    },
    TitleChanged(String),
    UrlChanged {
        url: String,
        is_tls: bool,
        tls_verified: bool,
    },
    NavigateRequest(String),
    NavigateForm {
        url: String,
        method: String,
        content_type: String,
        body: Vec<u8>,
    },
    LoadingChanged {
        loading: bool,
        progress: f32,
    },
    HoverLink(Option<String>),
    CursorChanged(CursorKind),
    FaviconReady {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
}

struct Enc(Vec<u8>);

impl Enc {
    fn new(tag: u8) -> Self {
        Self(vec![tag])
    }
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn bool(&mut self, v: bool) {
        self.0.push(if v { 1 } else { 0 });
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }
}

struct Dec<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Dec<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], &'static str> {
        if self.pos + n > self.data.len() {
            return Err("ipc truncated");
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, &'static str> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> Result<bool, &'static str> {
        Ok(self.u8()? != 0)
    }
    fn u16(&mut self) -> Result<u16, &'static str> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, &'static str> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, &'static str> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, &'static str> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> Result<Vec<u8>, &'static str> {
        let len = self.u32()? as usize;
        if len > 32 * 1024 * 1024 {
            return Err("ipc field too large");
        }
        Ok(self.take(len)?.to_vec())
    }
    fn str(&mut self) -> Result<String, &'static str> {
        let b = self.bytes()?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
}

impl BrowserToRenderer {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::SetFramebuffer { width, height, scale } => {
                let mut e = Enc::new(1);
                e.u32(*width);
                e.u32(*height);
                e.f32(*scale);
                e.0
            }
            Self::Navigate { req_id, url } => {
                let mut e = Enc::new(2);
                e.u64(*req_id);
                e.str(url);
                e.0
            }
            Self::ResourceResponse {
                req_id,
                status,
                final_url,
                content_type,
                headers,
                body,
                is_tls,
                tls_verified,
            } => {
                let mut e = Enc::new(3);
                e.u64(*req_id);
                e.u16(*status);
                e.str(final_url);
                e.str(content_type);
                e.u32(headers.len() as u32);
                for (k, v) in headers {
                    e.str(k);
                    e.str(v);
                }
                e.bytes(body);
                e.bool(*is_tls);
                e.bool(*tls_verified);
                e.0
            }
            Self::ResourceError { req_id, message } => {
                let mut e = Enc::new(4);
                e.u64(*req_id);
                e.str(message);
                e.0
            }
            Self::Resize { width, height, scale } => {
                let mut e = Enc::new(5);
                e.u32(*width);
                e.u32(*height);
                e.f32(*scale);
                e.0
            }
            Self::MouseMove { x, y } => {
                let mut e = Enc::new(6);
                e.f32(*x);
                e.f32(*y);
                e.0
            }
            Self::MouseDown { button, x, y } => {
                let mut e = Enc::new(7);
                e.u8(*button);
                e.f32(*x);
                e.f32(*y);
                e.0
            }
            Self::MouseUp { button, x, y } => {
                let mut e = Enc::new(8);
                e.u8(*button);
                e.f32(*x);
                e.f32(*y);
                e.0
            }
            Self::Scroll { dx, dy } => {
                let mut e = Enc::new(9);
                e.f32(*dx);
                e.f32(*dy);
                e.0
            }
            Self::KeyDown { key_code, shift, ctrl, cmd } => {
                let mut e = Enc::new(10);
                e.u32(*key_code);
                e.bool(*shift);
                e.bool(*ctrl);
                e.bool(*cmd);
                e.0
            }
            Self::TextInput { text } => {
                let mut e = Enc::new(11);
                e.str(text);
                e.0
            }
            Self::SetTheme { dark_mode } => {
                let mut e = Enc::new(12);
                e.bool(*dark_mode);
                e.0
            }
            Self::SetJsEnabled { enabled } => {
                let mut e = Enc::new(13);
                e.bool(*enabled);
                e.0
            }
            Self::Reload => Enc::new(14).0,
            Self::Tick => Enc::new(15).0,
            Self::Shutdown => Enc::new(16).0,
            Self::NavigateForm { req_id, url, method, content_type, body } => {
                let mut e = Enc::new(17);
                e.u64(*req_id);
                e.str(url);
                e.str(method);
                e.str(content_type);
                e.bytes(body);
                e.0
            }
        }
    }

    pub fn decode(data: &[u8]) -> Result<Self, &'static str> {
        let mut d = Dec::new(data);
        match d.u8()? {
            1 => Ok(Self::SetFramebuffer { width: d.u32()?, height: d.u32()?, scale: d.f32()? }),
            2 => Ok(Self::Navigate { req_id: d.u64()?, url: d.str()? }),
            3 => {
                let req_id = d.u64()?;
                let status = d.u16()?;
                let final_url = d.str()?;
                let content_type = d.str()?;
                let hcount = d.u32()? as usize;
                let mut headers = Vec::with_capacity(hcount.min(256));
                for _ in 0..hcount {
                    headers.push((d.str()?, d.str()?));
                }
                let body = d.bytes()?;
                let is_tls = d.bool()?;
                let tls_verified = d.bool()?;
                Ok(Self::ResourceResponse {
                    req_id,
                    status,
                    final_url,
                    content_type,
                    headers,
                    body,
                    is_tls,
                    tls_verified,
                })
            }
            4 => Ok(Self::ResourceError { req_id: d.u64()?, message: d.str()? }),
            5 => Ok(Self::Resize { width: d.u32()?, height: d.u32()?, scale: d.f32()? }),
            6 => Ok(Self::MouseMove { x: d.f32()?, y: d.f32()? }),
            7 => Ok(Self::MouseDown { button: d.u8()?, x: d.f32()?, y: d.f32()? }),
            8 => Ok(Self::MouseUp { button: d.u8()?, x: d.f32()?, y: d.f32()? }),
            9 => Ok(Self::Scroll { dx: d.f32()?, dy: d.f32()? }),
            10 => Ok(Self::KeyDown {
                key_code: d.u32()?,
                shift: d.bool()?,
                ctrl: d.bool()?,
                cmd: d.bool()?,
            }),
            11 => Ok(Self::TextInput { text: d.str()? }),
            12 => Ok(Self::SetTheme { dark_mode: d.bool()? }),
            13 => Ok(Self::SetJsEnabled { enabled: d.bool()? }),
            14 => Ok(Self::Reload),
            15 => Ok(Self::Tick),
            16 => Ok(Self::Shutdown),
            17 => Ok(Self::NavigateForm {
                req_id: d.u64()?,
                url: d.str()?,
                method: d.str()?,
                content_type: d.str()?,
                body: d.bytes()?,
            }),
            _ => Err("unknown BrowserToRenderer tag"),
        }
    }
}

impl RendererToBrowser {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Ready { pid, sandbox_active, sandbox_mechanism } => {
                let mut e = Enc::new(1);
                e.u32(*pid);
                e.bool(*sandbox_active);
                e.str(sandbox_mechanism);
                e.0
            }
            Self::FrameReady { width, height, seq } => {
                let mut e = Enc::new(2);
                e.u32(*width);
                e.u32(*height);
                e.u64(*seq);
                e.0
            }
            Self::RequestResource { req_id, url, method, headers, body, is_top_level, initiator_origin } => {
                let mut e = Enc::new(3);
                e.u64(*req_id);
                e.str(url);
                e.str(method);
                e.u32(headers.len() as u32);
                for (k, v) in headers {
                    e.str(k);
                    e.str(v);
                }
                e.bytes(body);
                e.bool(*is_top_level);
                e.str(initiator_origin);
                e.0
            }
            Self::TitleChanged(t) => {
                let mut e = Enc::new(4);
                e.str(t);
                e.0
            }
            Self::UrlChanged { url, is_tls, tls_verified } => {
                let mut e = Enc::new(5);
                e.str(url);
                e.bool(*is_tls);
                e.bool(*tls_verified);
                e.0
            }
            Self::NavigateRequest(u) => {
                let mut e = Enc::new(6);
                e.str(u);
                e.0
            }
            Self::LoadingChanged { loading, progress } => {
                let mut e = Enc::new(7);
                e.bool(*loading);
                e.f32(*progress);
                e.0
            }
            Self::HoverLink(opt) => {
                let mut e = Enc::new(8);
                match opt {
                    Some(s) => {
                        e.bool(true);
                        e.str(s);
                    }
                    None => e.bool(false),
                }
                e.0
            }
            Self::CursorChanged(c) => {
                let mut e = Enc::new(9);
                e.u32(*c as u32);
                e.0
            }
            Self::FaviconReady { width, height, rgba } => {
                let mut e = Enc::new(10);
                e.u32(*width);
                e.u32(*height);
                e.bytes(rgba);
                e.0
            }
            Self::NavigateForm { url, method, content_type, body } => {
                let mut e = Enc::new(11);
                e.str(url);
                e.str(method);
                e.str(content_type);
                e.bytes(body);
                e.0
            }
        }
    }

    pub fn decode(data: &[u8]) -> Result<Self, &'static str> {
        let mut d = Dec::new(data);
        match d.u8()? {
            1 => Ok(Self::Ready {
                pid: d.u32()?,
                sandbox_active: d.bool()?,
                sandbox_mechanism: d.str()?,
            }),
            2 => Ok(Self::FrameReady { width: d.u32()?, height: d.u32()?, seq: d.u64()? }),
            3 => {
                let req_id = d.u64()?;
                let url = d.str()?;
                let method = d.str()?;
                let hcount = d.u32()? as usize;
                let mut headers = Vec::with_capacity(hcount.min(256));
                for _ in 0..hcount {
                    headers.push((d.str()?, d.str()?));
                }
                let body = d.bytes()?;
                let is_top_level = d.bool()?;
                let initiator_origin = d.str()?;
                Ok(Self::RequestResource {
                    req_id,
                    url,
                    method,
                    headers,
                    body,
                    is_top_level,
                    initiator_origin,
                })
            }
            4 => Ok(Self::TitleChanged(d.str()?)),
            5 => Ok(Self::UrlChanged {
                url: d.str()?,
                is_tls: d.bool()?,
                tls_verified: d.bool()?,
            }),
            6 => Ok(Self::NavigateRequest(d.str()?)),
            7 => Ok(Self::LoadingChanged { loading: d.bool()?, progress: d.f32()? }),
            8 => {
                let has = d.bool()?;
                Ok(Self::HoverLink(if has { Some(d.str()?) } else { None }))
            }
            9 => {
                let c = match d.u32()? {
                    1 => CursorKind::Pointer,
                    2 => CursorKind::Text,
                    3 => CursorKind::Grab,
                    _ => CursorKind::Default,
                };
                Ok(Self::CursorChanged(c))
            }
            10 => Ok(Self::FaviconReady {
                width: d.u32()?,
                height: d.u32()?,
                rgba: d.bytes()?,
            }),
            11 => Ok(Self::NavigateForm {
                url: d.str()?,
                method: d.str()?,
                content_type: d.str()?,
                body: d.bytes()?,
            }),
            _ => Err("unknown RendererToBrowser tag"),
        }
    }
}
