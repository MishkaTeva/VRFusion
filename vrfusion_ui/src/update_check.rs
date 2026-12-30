//! Non-blocking GitHub Releases update check for the PC Control Center.
//! Uses Windows built-in `curl.exe` from System32 so no extra Cargo dependency is needed.
use crate::process::run_process_with_timeout;
#[cfg(windows)]
use crate::process::run_process_with_timeout_env;
#[cfg(windows)]
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const APP_VERSION: &str = include_str!("../../tools/release/version.txt");
const PC_PAYLOAD: &str = include_str!("../../tools/release/pc_payload.txt");
pub(crate) const RELEASES_API_URL: &str =
    "https://api.github.com/repos/MishkaTeva/VRFusion/releases/latest";
pub(crate) const ALLOWED_RELEASE_PREFIX: &str =
    "https://github.com/MishkaTeva/VRFusion/releases/";
const MAX_RESPONSE_BYTES: usize = 65_536;
const MAX_JSON_DEPTH: usize = 32;
const FETCH_TIMEOUT: Duration = Duration::from_secs(6);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(110);
const MAX_REDIRECTS:usize=5;
const MAX_HEADER_BYTES:usize=32768;
const MAX_DOWNLOAD_URL_BYTES:usize=8192;
const CHECK_COOLDOWN: Duration = Duration::from_secs(60);
const DOWNLOAD_PREFIX: &str = "https://github.com/MishkaTeva/VRFusion/releases/download/";
const MAX_ASSET_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssetInfo {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReleaseInfo {
    pub(crate) tag: String,
    pub(crate) version: (u32, u32, u32),
    pub(crate) url: String,
    pub(crate) pc_asset: Option<AssetInfo>,
}

pub(crate) fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    if raw.is_empty() || raw.len() > 32 {
        return None;
    }
    let body = raw
        .strip_prefix('v')
        .or_else(|| raw.strip_prefix('V'))
        .unwrap_or(raw);
    // The release tag includes a leading v; reserve that byte even for
    // inputs without a prefix so packaging and installer limits agree.
    if body.len()>31{return None;}
    let mut parts = body.split('.');
    let major = parse_part(parts.next()?)?;
    let minor = parse_part(parts.next()?)?;
    let patch = parse_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_part(part: &str) -> Option<u32> {
    if part.is_empty() || (part.len()>1 && part.starts_with('0')) || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Android and the release packager use canonical signed Int32 parts.
    part.parse::<i32>().ok().map(|v|v as u32)
}

pub(crate) fn is_newer(latest: (u32, u32, u32), current: (u32, u32, u32)) -> bool {
    latest > current
}

pub(crate) fn valid_release_url(url: &str) -> bool {
    if url.len() <= ALLOWED_RELEASE_PREFIX.len() || url.len() > 256 {
        return false;
    }
    let Some(rest) = url.strip_prefix(ALLOWED_RELEASE_PREFIX) else {
        return false;
    };
    if rest.is_empty() || rest.contains("..") || rest.contains("//") {
        return false;
    }
    rest.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

fn valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// GitHub asset URLs redirect to a signed CDN path. Never allow curl to
// follow an arbitrary Location itself, and do not rewrite its signed query.
fn allowed_download_url(url:&str)->bool{
    if url.len()>MAX_DOWNLOAD_URL_BYTES || !url.bytes().all(|b|b.is_ascii_graphic() && b!=b'\\' && b!=b'#'){return false;}
    if !url.get(..8).is_some_and(|p|p.eq_ignore_ascii_case("https://")){return false;}
    let rest=&url[8..];
    let Some(end)=rest.find('/') else{return false;};
    let authority=&rest[..end];
    let host=authority.strip_suffix(":443").unwrap_or(authority);
    ["github.com","objects.githubusercontent.com","release-assets.githubusercontent.com"]
        .iter().any(|allowed|host.eq_ignore_ascii_case(allowed))
}

#[derive(Debug,PartialEq,Eq)]
enum DownloadResponse<'a>{Complete,Redirect(&'a str)}

fn download_response(headers:&[u8])->Option<DownloadResponse<'_>>{
    if headers.is_empty()||headers.len()>MAX_HEADER_BYTES{return None;}
    let text=std::str::from_utf8(headers).ok()?.strip_suffix("\r\n\r\n")?;
    let mut blocks=text.split("\r\n\r\n").peekable();
    while let Some(block)=blocks.next(){
        let mut lines=block.split("\r\n");
        let (version,status)=lines.next()?.split_once(' ')?;
        if !matches!(version,"HTTP/1.0"|"HTTP/1.1"|"HTTP/2"|"HTTP/3"){return None;}
        if status.bytes().any(|b|b<0x20||b==0x7f){return None;}
        let code=status.split_once(' ').map_or(status,|(code,_)|code);
        if code.len()!=3||!code.bytes().all(|b|b.is_ascii_digit()){return None;}
        let code: u16=code.parse().ok()?;
        let mut location=None;
        for line in lines{
            let (name,value)=line.split_once(':')?;
            if name.is_empty()||!name.bytes().all(|b|b.is_ascii_alphanumeric()||b"!#$%&'*+-.^_`|~".contains(&b)){return None;}
            if value.bytes().any(|b|b<0x20&&b!=b'\t'||b==0x7f){return None;}
            if name.eq_ignore_ascii_case("location"){
                if location.is_some(){return None;}
                location=Some(value.trim_matches([' ','\t']));
            }
        }
        // Only interim 1xx blocks may precede the final response. A 101
        // protocol switch is not an interim HTTP release response.
        if (100..200).contains(&code)&&code!=101{
            if blocks.peek().is_none(){return None;}
            continue;
        }
        if blocks.peek().is_some(){return None;}
        return match code{
            200=>Some(DownloadResponse::Complete),
            301|302|303|307|308=>location.filter(|url|allowed_download_url(url)).map(DownloadResponse::Redirect),
            _=>None,
        };
    }
    None
}

fn follow_download_redirects(start:&str,deadline:Instant,mut now:impl FnMut()->Instant,
    mut request:impl FnMut(&str,Duration)->Option<Vec<u8>>)->bool{
    let mut url=start.to_owned();
    let mut seen=std::collections::HashSet::new();
    for hop in 0..=MAX_REDIRECTS{
        if !allowed_download_url(&url)||!seen.insert(url.clone()){return false;}
        let Some(left)=deadline.checked_duration_since(now()).filter(|v|!v.is_zero()) else{return false;};
        let Some(headers)=request(&url,left) else{return false;};
        if now()>=deadline{return false;}
        match download_response(&headers){
            Some(DownloadResponse::Complete)=>return true,
            Some(DownloadResponse::Redirect(next)) if hop<MAX_REDIRECTS=>url=next.to_owned(),
            _=>return false,
        }
    }
    false
}

fn valid_pc_asset_url(url: &str) -> bool {
    url.starts_with(DOWNLOAD_PREFIX) && valid_release_url(url)
}

fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 32
        && tag
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'v' | b'V' | b'.'))
}

struct JsonCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonCursor<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, expected: u8) -> Option<()> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Some(())
        } else {
            None
        }
    }

    fn read_hex4(&mut self) -> Option<u16> {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = *self.bytes.get(self.pos)?;
            self.pos += 1;
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return None,
            };
            val = (val << 4) | digit;
        }
        Some(val)
    }

    fn read_string(&mut self, capture: bool) -> Option<Option<String>> {
        self.expect(b'"')?;
        let mut out = capture.then(String::new);
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            match b {
                b'"' => return Some(out),
                0x00..=0x1f => return None,
                b'\\' => {
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    let ch = match esc {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{0008}',
                        b'f' => '\u{000c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let code = self.read_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return None;
                                }
                                self.pos += 2;
                                let low = self.read_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return None;
                                }
                                let scalar = 0x10000
                                    + (((code - 0xD800) as u32) << 10)
                                    + ((low - 0xDC00) as u32);
                                char::from_u32(scalar)?
                            } else {
                                char::from_u32(code as u32)?
                            }
                        }
                        _ => return None,
                    };
                    if let Some(buf) = out.as_mut() {
                        buf.push(ch);
                    }
                }
                b if b < 0x80 => {
                    if let Some(buf) = out.as_mut() {
                        buf.push(b as char);
                    }
                }
                _ => {
                    // Validate only this scalar: revalidating the remaining suffix
                    // at every non-ASCII byte would make long release bodies quadratic.
                    let width = match b {
                        0xc2..=0xdf => 2,
                        0xe0..=0xef => 3,
                        0xf0..=0xf4 => 4,
                        _ => return None,
                    };
                    let start = self.pos - 1;
                    let end = start.checked_add(width)?;
                    let scalar = std::str::from_utf8(self.bytes.get(start..end)?).ok()?;
                    let ch = scalar.chars().next()?;
                    self.pos = end;
                    if let Some(buf) = out.as_mut() {
                        buf.push(ch);
                    }
                }
            }
        }
        None
    }

    fn read_bool(&mut self) -> Option<bool> {
        if self.bytes.get(self.pos..self.pos + 4) == Some(b"true") {
            self.pos += 4;
            Some(true)
        } else if self.bytes.get(self.pos..self.pos + 5) == Some(b"false") {
            self.pos += 5;
            Some(false)
        } else {
            None
        }
    }

    fn skip_value(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_JSON_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'"' => {
                self.read_string(false)?;
                Some(())
            }
            b'{' => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Some(());
                }
                loop {
                    self.skip_ws();
                    self.read_string(false)?;
                    self.skip_ws();
                    self.expect(b':')?;
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b'}' => {
                            self.pos += 1;
                            return Some(());
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Some(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b']' => {
                            self.pos += 1;
                            return Some(());
                        }
                        _ => return None,
                    }
                }
            }
            b't' => {
                if self.read_bool()? {
                    Some(())
                } else {
                    None
                }
            }
            b'f' => {
                if !self.read_bool()? {
                    Some(())
                } else {
                    None
                }
            }
            b'n' => {
                if self.bytes.get(self.pos..self.pos + 4) == Some(b"null") {
                    self.pos += 4;
                    Some(())
                } else {
                    None
                }
            }
            b'-' | b'0'..=b'9' => self.skip_number(),
            _ => None,
        }
    }

    fn read_u64(&mut self) -> Option<u64> {
        let start = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) { self.pos += 1; }
        if self.pos == start || (self.pos-start>1 && self.bytes[start]==b'0') { return None; }
        std::str::from_utf8(&self.bytes[start..self.pos]).ok()?.parse().ok()
    }

    fn parse_pc_assets(&mut self) -> Option<Vec<AssetInfo>> {
        self.expect(b'[')?;
        self.skip_ws();
        if self.peek() == Some(b']') { self.pos += 1; return Some(Vec::new()); }
        let mut found = Vec::new();
        loop {
            self.skip_ws();
            self.expect(b'{')?;
            self.skip_ws();
            let (mut name, mut url, mut digest, mut size) = (None, None, None, None);
            let mut seen=0u8;
            if self.peek() != Some(b'}') {
                loop {
                    self.skip_ws();
                    let key = self.read_string(true)??;
                    self.skip_ws(); self.expect(b':')?; self.skip_ws();
                    let bit=match key.as_str() {"name"=>1,"browser_download_url"=>2,"digest"=>4,"size"=>8,_=>0};
                    if seen & bit != 0 {return None;}
                    seen |= bit;
                    match key.as_str() {
                        "name" => name = Some(self.read_string(true)??),
                        "browser_download_url" => url = Some(self.read_string(true)??),
                        "digest" => digest = if self.peek() == Some(b'n') { self.skip_value(2)?; None } else { Some(self.read_string(true)??) },
                        "size" => size = Some(self.read_u64()?),
                        _ => self.skip_value(2)?,
                    }
                    self.skip_ws();
                    match self.peek()? { b',' => self.pos += 1, b'}' => { self.pos += 1; break; } _ => return None }
                }
            } else { self.pos += 1; }
            if let (Some(n), Some(u), Some(d), Some(sz)) = (name, url, digest, size) {
                if n.starts_with("VRFusion_PC_Binaries_") && n.ends_with(".zip")
                    && (1..=MAX_ASSET_BYTES).contains(&sz) && valid_pc_asset_url(&u) {
                    if let Some(hex) = d.strip_prefix("sha256:").filter(|h| valid_hex64(h)) {
                        found.push(AssetInfo { name: n, url: u, sha256: hex.to_ascii_lowercase(), size: sz });
                    }
                }
            }
            self.skip_ws();
            match self.peek()? { b',' => self.pos += 1, b']' => { self.pos += 1; return Some(found); } _ => return None }
        }
    }

    fn skip_number(&mut self) -> Option<()> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let first = *self.bytes.get(self.pos)?;
        if first == b'0' {
            self.pos += 1;
        } else if first.is_ascii_digit() {
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        } else {
            return None;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return None;
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return None;
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        Some(())
    }
}

/// Parses the top-level GitHub `/releases/latest` JSON object without matching
/// nested objects or strings inside `body`.
fn parse_release_response(json: &str) -> Option<ReleaseInfo> {
    if json.is_empty() || json.len() > MAX_RESPONSE_BYTES {
        return None;
    }
    let mut cursor = JsonCursor::new(json);
    cursor.skip_ws();
    cursor.expect(b'{')?;
    cursor.skip_ws();

    let mut tag_name: Option<String> = None;
    let mut html_url: Option<String> = None;
    let mut draft: Option<bool> = None;
    let mut prerelease: Option<bool> = None;
    let mut pc_assets: Option<Vec<AssetInfo>> = None;

    if cursor.peek() != Some(b'}') {
        loop {
            cursor.skip_ws();
            let key = cursor.read_string(true)??;
            cursor.skip_ws();
            cursor.expect(b':')?;
            cursor.skip_ws();
            match key.as_str() {
                "tag_name" => {
                    if tag_name.is_some() {
                        return None;
                    }
                    tag_name = Some(cursor.read_string(true)??);
                }
                "html_url" => {
                    if html_url.is_some() {
                        return None;
                    }
                    html_url = Some(cursor.read_string(true)??);
                }
                "draft" => {
                    if draft.is_some() {
                        return None;
                    }
                    draft = Some(cursor.read_bool()?);
                }
                "prerelease" => {
                    if prerelease.is_some() {
                        return None;
                    }
                    prerelease = Some(cursor.read_bool()?);
                }
                "assets" => {if pc_assets.is_some(){return None;} pc_assets=Some(cursor.parse_pc_assets()?);}
                _ => cursor.skip_value(1)?,
            }
            cursor.skip_ws();
            match cursor.peek()? {
                b',' => cursor.pos += 1,
                b'}' => {
                    cursor.pos += 1;
                    break;
                }
                _ => return None,
            }
        }
    } else {
        cursor.pos += 1;
    }

    cursor.skip_ws();
    if cursor.pos != cursor.bytes.len() {
        return None;
    }
    if draft.unwrap_or(false) || prerelease.unwrap_or(false) {
        return None;
    }
    let tag = tag_name?;
    let url = html_url?;
    if !valid_tag(&tag) || !valid_release_url(&url) || url != format!("{ALLOWED_RELEASE_PREFIX}tag/{tag}") {
        return None;
    }
    let version = parse_semver(&tag)?;
    // Bind to the exact tag after all members have been read, in any JSON order.
    let pc_asset=pc_assets.unwrap_or_default().into_iter().find(|asset|exact_asset(asset,&tag));
    Some(ReleaseInfo { tag, version, url, pc_asset })
}

fn exact_asset(asset:&AssetInfo,tag:&str)->bool{
    let name=format!("VRFusion_PC_Binaries_{tag}.zip");
    valid_tag(tag) && parse_semver(tag).is_some() && asset.name==name
        && asset.url==format!("{DOWNLOAD_PREFIX}{tag}/{name}")
        && valid_pc_asset_url(&asset.url) && valid_hex64(&asset.sha256)
        && (1..=MAX_ASSET_BYTES).contains(&asset.size)
}

#[cfg(test)]
fn parse_latest_release(json:&str,current_version:&str)->Option<ReleaseInfo>{
    let info=parse_release_response(json)?;
    is_newer(info.version,parse_semver(current_version)?).then_some(info)
}

#[cfg(windows)]
fn system_curl_path() -> Option<PathBuf> {
    let sys_root = std::env::var_os("SystemRoot")?;
    let path = PathBuf::from(sys_root).join("System32").join("curl.exe");
    path.is_file().then_some(path)
}

#[cfg(not(windows))]
fn system_curl_path() -> Option<PathBuf> {
    None
}

fn fetch_latest_release() -> Result<Option<ReleaseInfo>, ()> {
    let curl = system_curl_path().ok_or(())?;
    let user_agent = format!("User-Agent: VRFusion-PC/{APP_VERSION}");
    let out = run_process_with_timeout(
        &curl,
        &[
            "-q","-fsS","--proto","=https",
            "--max-time",
            "5",
            "--max-filesize",
            "65536",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            &user_agent,
            RELEASES_API_URL,
        ],
        FETCH_TIMEOUT,
        false,
    )
    .map_err(|_|())?;
    if !out.status.success() || out.stdout.is_empty() || out.stdout.len() > MAX_RESPONSE_BYTES {return Err(());}
    let text=std::str::from_utf8(&out.stdout).map_err(|_|())?;
    let info=parse_release_response(text).ok_or(())?;
    Ok(is_newer(info.version,parse_semver(APP_VERSION).ok_or(())?).then_some(info))
}

#[cfg(windows)]
pub(crate) fn open_release_url(url: &str) -> bool {
    if !valid_release_url(url) {
        return false;
    }
    use std::ffi::c_void;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        )
    };
    rc > 32
}

#[cfg(not(windows))]
pub(crate) fn open_release_url(_url: &str) -> bool {
    false
}

#[cfg(windows)]
fn system_powershell() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("SystemRoot")?)
        .join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    path.is_file().then_some(path)
}

/// No in-place update for a git checkout or an arbitrary fallback path.
pub(crate) fn portable_install(root:&std::path::Path,exe:&std::path::Path)->bool{
    let (Ok(root),Ok(exe))=(root.canonicalize(),exe.canonicalize()) else{return false;};
    root.parent().is_some() && exe.parent()==Some(root.as_path()) && exe.file_name().is_some_and(|n|n.eq_ignore_ascii_case("vrfusion_ui.exe"))
        && root.join("Start_VR_Session.bat").is_file()
        && root.ancestors().all(|p|std::fs::symlink_metadata(p.join(".git")).is_err_and(|e|e.kind()==std::io::ErrorKind::NotFound))
}
pub(crate) fn current_portable_install(root:&std::path::Path)->bool{
    std::env::current_exe().is_ok_and(|exe|portable_install(root,&exe))
}

#[cfg(windows)]
struct OwnedStage(PathBuf);
#[cfg(windows)]
impl Drop for OwnedStage{
    fn drop(&mut self){
        if !self.0.as_os_str().is_empty(){let _=std::fs::remove_dir_all(&self.0);}
    }
}

#[cfg(windows)]
fn download_and_launch_installer(asset: AssetInfo, tag:String, root_dir: PathBuf) -> bool {
    if !exact_asset(&asset,&tag) {
        return false;
    }
    let (Some(curl), Some(ps), Ok(exe)) = (system_curl_path(), system_powershell(), std::env::current_exe()) else {
        return false;
    };
    if !portable_install(&root_dir,&exe){return false;}
    // Probe the same launch gate/owner before downloading; the installer
    // acquires both for the entire transaction and rollback after UI exit.
    let idle_cmd=format!("{SESSION_GUARD_PS1}\n{GUARD_PROBE_PS1}");
    let pid_s=std::process::id().to_string();
    let Ok(probe)=run_process_with_timeout_env(&ps,&["-NoProfile","-NonInteractive","-Command",&idle_cmd],
        &[(OsStr::new("VRFUSION_UPDATE_PATH"),root_dir.as_os_str()),
          (OsStr::new("VRFUSION_UPDATE_PID"),OsStr::new(&pid_s))],FETCH_TIMEOUT,false) else{return false;};
    if !probe.status.success(){return false;}
    let Some(started_ticks)=std::str::from_utf8(&probe.stdout).ok().and_then(|s|s.trim().parse::<i64>().ok()).filter(|v|*v>0)
        else{return false;};
    let started_s=started_ticks.to_string();
    let Some(epoch)=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d|d.as_nanos()) else{return false;};
    let path=std::env::temp_dir().join(format!("vrfusion-update-{}-{epoch}",std::process::id()));
    if std::fs::create_dir(&path).is_err(){return false;}
    let mut stage=OwnedStage(path);
    let zip=stage.0.join("update.zip");
    // The bounded curl runner takes UTF-8 args; refuse an unrepresentable
    // Windows path rather than silently targeting a different file.
    let Some(zip_s)=zip.to_str() else{return false;};
    let max_size = asset.size.to_string();
    let deadline=Instant::now()+DOWNLOAD_TIMEOUT;
    let downloaded=follow_download_redirects(&asset.url,deadline,Instant::now,|url,left|{
        // A positive millisecond curl timeout; the outer deadline stays exact.
        let timeout=format!("{:.3}",left.as_secs_f64().max(0.001));
        let out=run_process_with_timeout(&curl,&[
            "-q","-fsS","--dump-header","-","--suppress-connect-headers","--globoff",
            "--proto","=https","--max-redirs","0","--max-filesize",&max_size,
            "--output",zip_s,"--max-time",&timeout,"--",url,
        ],left,false).ok()?;
        out.status.success().then_some(out.stdout)
    });
    if !downloaded || std::fs::metadata(&zip).ok().map(|m| m.len()) != Some(asset.size) {
        return false;
    }
    // Streaming .NET SHA-256 works in WinPS without module auto-loading
    // and never allocates a 200 MiB archive as one buffer.
    let hash_out=run_process_with_timeout_env(&ps,&["-NoProfile","-NonInteractive","-Command",HASH_PROBE_PS1],
        &[(OsStr::new("VRFUSION_UPDATE_PATH"),zip.as_os_str())],Duration::from_secs(20),false);
    let ok_hash = hash_out.ok().filter(|o| o.status.success())
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == asset.sha256);
    if !ok_hash {
        return false;
    }
    let script = stage.0.join("apply_update.ps1");
    if std::fs::write(&script, UPDATER_PS1.replace("__VRFUSION_PAYLOAD__",PC_PAYLOAD.trim()).replace("__VRFUSION_SESSION_GUARD__",SESSION_GUARD_PS1)).is_err() {
        return false;
    }
    use std::os::windows::process::CommandExt;
    let spawned = std::process::Command::new(&ps)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-ZipPath").arg(&zip).arg("-RootDir")
        .arg(&root_dir)
        .args(["-CurrentExe"])
        .arg(&exe)
        .args(["-WaitPid",&pid_s,"-WaitStartedTicks",&started_s,"-StageDir"])
        .arg(&stage.0)
        .args(["-ExpectedSha",&asset.sha256,"-ExpectedVersion",tag.trim_start_matches(['v','V'])])
        .creation_flags(crate::CREATE_NO_WINDOW)
        .spawn();
    if spawned.is_err() { return false; }
    stage.0=PathBuf::new(); // installer owns cleanup after spawn
    true
}

#[cfg(not(windows))]
fn download_and_launch_installer(_asset: AssetInfo, _tag:String, _root_dir: PathBuf) -> bool { false }

const SESSION_GUARD_PS1: &str = r#"
function Normalize-UpdateDirectory([string]$path){
    $full=[IO.Path]::GetFullPath($path)
    $volume=[IO.Path]::GetPathRoot($full)
    $trimmed=$full.TrimEnd('\','/')
    if($trimmed -ieq $volume.TrimEnd('\','/')){return $volume}
    return $trimmed
}
function Exit-UpdateLocks($locks){
    if(-not $locks){return}
    try{if($locks.OwnerHeld){$locks.Owner.ReleaseMutex()}}
    finally{
        try{if($locks.Owner){$locks.Owner.Dispose()}}
        finally{
            try{if($locks.GateHeld){$locks.Gate.ReleaseMutex()}}
            finally{if($locks.Gate){$locks.Gate.Dispose()}}
        }
    }
}
function Enter-UpdateLocks([string]$root){
    # Match Start_VR_Session.ps1 on Windows: uppercase full path, UTF8,
    # uppercase hexadecimal SHA-256, session-local Gate then Owner.
    $keyPath=[IO.Path]::GetFullPath($root).ToUpperInvariant()
    $hash=[Security.Cryptography.SHA256]::Create()
    try{$key=[BitConverter]::ToString($hash.ComputeHash([Text.Encoding]::UTF8.GetBytes($keyPath))).Replace('-','')}
    finally{$hash.Dispose()}
    $locks=[pscustomobject]@{Gate=$null;Owner=$null;GateHeld=$false;OwnerHeld=$false}
    try{
        $locks.Gate=[Threading.Mutex]::new($false,"VRFusion-Gate-$key")
        $locks.Owner=[Threading.Mutex]::new($false,"VRFusion-Owner-$key")
        try{$locks.GateHeld=$locks.Gate.WaitOne(0)}
        catch [Threading.AbandonedMutexException]{$locks.GateHeld=$true;throw 'Launcher gate was abandoned; retry after verifying session state.'}
        if(-not $locks.GateHeld){throw 'Launcher gate is busy; stop the VRFusion session first.'}
        try{$locks.OwnerHeld=$locks.Owner.WaitOne(0)}
        catch [Threading.AbandonedMutexException]{$locks.OwnerHeld=$true;throw 'Launcher owner was abandoned; retry after verifying session state.'}
        if(-not $locks.OwnerHeld){throw 'Launcher owner is busy; stop the VRFusion session first.'}
        return $locks
    }catch{Exit-UpdateLocks $locks;throw}
}
function Assert-NoVr(){
    if(Get-Process -Name vrserver,vrcompositor,vrmonitor,vrstartup,vrfusion_overlay,vrfusion_gpu_consumer,vrfusion_audio_bridge,vrfusion_render_cap_watchdog -ErrorAction SilentlyContinue){
        throw 'Close SteamVR and the VRFusion session before updating.'
    }
}
"#;

// No filesystem path is interpolated into shell source. WinPS treats smart
// quotes as delimiters too; child-only environment values remain plain data.
const GUARD_PROBE_PS1: &str = r#"
$ErrorActionPreference='Stop'
$locks=$null
$p=$null
try{
    $root=Normalize-UpdateDirectory $env:VRFUSION_UPDATE_PATH
    $locks=Enter-UpdateLocks $root
    Assert-NoVr
    $sourcePid=[int]::Parse($env:VRFUSION_UPDATE_PID,[Globalization.CultureInfo]::InvariantCulture)
    $p=Get-Process -Id $sourcePid -ErrorAction Stop
    if($p.HasExited){throw 'Original UI already exited.'}
    $stamp=$p.StartTime.ToFileTimeUtc()
    if($stamp -le 0){throw 'Original UI start time unavailable.'}
    [Console]::WriteLine($stamp.ToString([Globalization.CultureInfo]::InvariantCulture))
}catch{exit 1}
finally{try{if($p){$p.Dispose()}}finally{Exit-UpdateLocks $locks}}
"#;

const HASH_PROBE_PS1: &str = r#"
$ErrorActionPreference='Stop'
$h=[Security.Cryptography.SHA256]::Create()
$f=$null
try{
    $f=[IO.File]::OpenRead($env:VRFUSION_UPDATE_PATH)
    [BitConverter]::ToString($h.ComputeHash($f)).Replace('-','').ToLowerInvariant()
}finally{if($f){$f.Dispose()};$h.Dispose()}
"#;

const UPDATER_PS1: &str = r#"param([string]$ZipPath,[string]$RootDir,[string]$CurrentExe,[int]$WaitPid,[long]$WaitStartedTicks,[string]$StageDir,
 [string]$ExpectedSha,[string]$ExpectedVersion,[switch]$NoRestart)
$ErrorActionPreference='Stop'
$payload=@("__VRFUSION_PAYLOAD__" -split '\r?\n' | Where-Object { $_ -ne '' })
$journal=New-Object 'System.Collections.Generic.List[object]'
$created=New-Object 'System.Collections.Generic.List[string]'
$cleanupStage=$false
$recovery=$false
$committed=$false
$failure=$null
$allowRestart=$false
$sessionLocks=$null

function Assert-PlainPath([string]$path){
    $item=Get-Item -LiteralPath $path -Force -ErrorAction Stop
    if(($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Reparse point is not supported by the updater.'}
}
function Get-ZipSha([IO.Stream]$stream){
    $h=[Security.Cryptography.SHA256]::Create()
    try{[BitConverter]::ToString($h.ComputeHash($stream)).Replace('-','').ToLowerInvariant()}
    finally{$h.Dispose()}
}
__VRFUSION_SESSION_GUARD__
function Assert-Portable([string]$root,[string]$exe){
    if(-not [IO.Path]::IsPathRooted($root) -or $root -ieq [IO.Path]::GetPathRoot($root) -or $exe -ine (Join-Path $root 'vrfusion_ui.exe')){
        throw 'Automatic updates require the portable installation root.'
    }
    if(-not [IO.File]::Exists((Join-Path $root 'Start_VR_Session.bat'))){throw 'Missing portable installation marker.'}
    $dir=New-Object IO.DirectoryInfo($root)
    while($dir){
        Assert-PlainPath $dir.FullName
        if(Test-Path -LiteralPath (Join-Path $dir.FullName '.git')){throw 'Git checkout: automatic replacement is disabled.'}
        $dir=$dir.Parent
    }
}
# Only an explicitly missing PID is a normal exit. An access/lookup
# failure must never be treated as permission to replace a live image.
function Get-OriginalUiProcess([int]$processId){
    try{Get-Process -Id $processId -ErrorAction Stop}
    catch{
        if($_.FullyQualifiedErrorId -like 'NoProcessFoundForGivenId,*'){return $null}
        throw
    }
}
function Wait-OriginalUi($p,[long]$expectedStarted,[string]$exe){
    if(-not $p){return}
    try{
        if($p.HasExited){return}
        try{$stamp=$p.StartTime.ToFileTimeUtc()}
        catch{if($p.HasExited){return};throw}
        # Never accept an observed mismatch, including same-path PID reuse.
        if($stamp -ne $expectedStarted){throw 'Original UI process identity changed.'}
        $path=$null
        try{$path=$p.Path}
        catch{if($p.HasExited){return};throw}
        if(-not [string]::IsNullOrEmpty($path) -and $path -ine $exe){throw 'Original UI process identity changed.'}
        if($p.HasExited){return}
        if([string]::IsNullOrEmpty($path)){throw 'Original UI process path unavailable.'}
        try{$done=$p.WaitForExit(15000)}
        catch{if($p.HasExited){return};throw}
        if(-not $done){throw 'Control Center did not close in time.'}
    }finally{$p.Dispose()}
}
function Ensure-Parent([string]$root,[string]$parent){
    if($parent -ieq $root){return}
    if([IO.Directory]::Exists($parent)){Assert-PlainPath $parent; return}
    Ensure-Parent $root ([IO.Path]::GetDirectoryName($parent))
    [void][IO.Directory]::CreateDirectory($parent)
    $created.Add($parent)
}
try{
    $stage=[IO.Path]::GetFullPath($StageDir)
    $temp=Normalize-UpdateDirectory ([IO.Path]::GetTempPath())
    if(([IO.Path]::GetDirectoryName($stage) -ine $temp) -or
       ([IO.Path]::GetFileName($stage) -cnotmatch '\Avrfusion-update-[0-9]+-[0-9]+\z')){throw 'Invalid private update staging path.'}
    Assert-PlainPath $stage
    $zip=[IO.Path]::GetFullPath($ZipPath)
    if($zip -ine (Join-Path $stage 'update.zip')){throw 'ZIP is not owned by this stage.'}
    Assert-PlainPath $zip
    $cleanupStage=$true
    $root=Normalize-UpdateDirectory $RootDir
    $exe=[IO.Path]::GetFullPath($CurrentExe)
    Assert-Portable $root $exe
    Assert-PlainPath $exe
    if($WaitPid -le 0 -and -not $NoRestart){throw 'Missing original UI process.'}
    if($WaitPid -gt 0){
        if($WaitStartedTicks -le 0){throw 'Missing original UI start time.'}
        Wait-OriginalUi (Get-OriginalUiProcess $WaitPid) $WaitStartedTicks $exe
    }
    $sessionLocks=Enter-UpdateLocks $root
    $allowRestart=$true
    Assert-NoVr
    # Hash and extract the same opened archive. A later path lookup would
    # permit replacement between verification and extraction. Deny ordinary
    # writers and delete/rename sharing until extraction has finished.
    $zipStream=[IO.File]::Open($zip,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try{
    # Match the Rust download limit on the actual opened file.
    if($zipStream.Length -lt 1 -or $zipStream.Length -gt 200MB){throw 'ZIP size exceeds limit.'}
    if($ExpectedSha -notmatch '\A[0-9a-f]{64}\z' -or
       (Get-ZipSha $zipStream) -ine $ExpectedSha){throw 'ZIP SHA-256 mismatch.'}
    $zipStream.Position=0
    if($ExpectedVersion.Length -gt 31 -or $ExpectedVersion -notmatch '\A(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\z'){throw 'Invalid expected release version.'}
    foreach($part in $ExpectedVersion.Split('.')){
        [int]$value=0
        if(-not [int]::TryParse($part,[Globalization.NumberStyles]::None,[Globalization.CultureInfo]::InvariantCulture,[ref]$value)){
            throw 'Invalid expected release version.'
        }
    }
    Add-Type -AssemblyName System.IO.Compression
    $z=[IO.Compression.ZipArchive]::new($zipStream,[IO.Compression.ZipArchiveMode]::Read,$true)
    try{
        $entries=New-Object 'System.Collections.Generic.Dictionary[string,object]' ([StringComparer]::Ordinal)
        $total=0L
        foreach($e in $z.Entries){
            $rel=$e.FullName
            if($payload -cnotcontains $rel -or $entries.ContainsKey($rel)){throw 'Unexpected or duplicate ZIP path.'}
            if($e.Length -lt 0 -or $e.Length -gt 200MB){throw 'Invalid expanded file size.'}
            $total+=$e.Length
            if($total -gt 400MB){throw 'Expanded ZIP exceeds limit.'}
            $entries.Add($rel,$e)
        }
        if($entries.Count -ne $payload.Count){throw 'Release payload is incomplete.'}
        $v=$entries['tools/release/version.txt']
        $expectedBytes=[Text.Encoding]::ASCII.GetBytes($ExpectedVersion)
        if($v.Length -ne $expectedBytes.Length){throw 'Release version file does not match release tag.'}
        # Compare actual raw bytes, not a StreamReader that strips a BOM.
        $versionBytes=New-Object byte[] $expectedBytes.Length
        $stream=$v.Open()
        try{
            $offset=0
            while($offset -lt $versionBytes.Length){
                $n=$stream.Read($versionBytes,$offset,$versionBytes.Length-$offset)
                if($n -le 0){throw 'Release version file does not match release tag.'}
                $offset+=$n
            }
            if($stream.ReadByte() -ne -1){throw 'Release version file does not match release tag.'}
        }finally{$stream.Dispose()}
        if([BitConverter]::ToString($versionBytes) -cne [BitConverter]::ToString($expectedBytes)){throw 'Release version file does not match release tag.'}
        # Critical driver first, then all other files, UI executable last.
        # Preflight every target before extracting into the installation.
        $ordered=@('driver_vrfusion/bin/win64/driver_vrfusion.dll')+@($payload | Where-Object {$_ -cne 'driver_vrfusion/bin/win64/driver_vrfusion.dll' -and $_ -cne 'vrfusion_ui.exe'})+@('vrfusion_ui.exe')
        $nonce=[IO.Path]::GetFileName($stage)
        foreach($rel in $ordered){
            $dest=[IO.Path]::GetFullPath((Join-Path $root $rel))
            if(-not $dest.StartsWith($root+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Path escapes installation.'}
            $parent=[IO.Path]::GetDirectoryName($dest)
            $d=$parent
            while($d -ine $root){
                if(Test-Path -LiteralPath $d){Assert-PlainPath $d;if(-not [IO.Directory]::Exists($d)){throw 'Parent is not a directory.'}}
                $d=[IO.Path]::GetDirectoryName($d)
            }
            $had=Test-Path -LiteralPath $dest
            if($had){
                Assert-PlainPath $dest
                if(-not [IO.File]::Exists($dest)){throw 'Destination is not a file.'}
                $lock=[IO.File]::Open($dest,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
                $lock.Dispose()
            }
            $tmp=$dest+'.'+$nonce+'.new'
            $bak=$dest+'.'+$nonce+'.bak'
            $rollback=$dest+'.'+$nonce+'.rollback'
            if((Test-Path -LiteralPath $tmp) -or (Test-Path -LiteralPath $bak) -or (Test-Path -LiteralPath $rollback)){throw 'Update staging name already exists.'}
            $journal.Add([pscustomobject]@{Rel=$rel;Dest=$dest;Temp=$tmp;Backup=$bak;Rollback=$rollback;Had=$had;Prepared=$false;Applied=$false;Attempted=$false})
        }
        $extractBuffer=New-Object byte[] 65536
        foreach($j in $journal){
            Ensure-Parent $root ([IO.Path]::GetDirectoryName($j.Dest))
            $out=[IO.File]::Open($j.Temp,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
            $j.Prepared=$true
            try{
                $inputStream=$entries[$j.Rel].Open()
                try{
                    # Declared lengths were checked above, but a decoder may
                    # expose more bytes than its ZIP metadata declares. Never
                    # write past that budget, even before the final check.
                    $remaining=[long]$entries[$j.Rel].Length
                    while($remaining -gt 0){
                        $wanted=[int][Math]::Min([long]$extractBuffer.Length,$remaining)
                        $read=$inputStream.Read($extractBuffer,0,$wanted)
                        if($read -le 0 -or $read -gt $wanted){throw 'ZIP extraction length mismatch.'}
                        $out.Write($extractBuffer,0,$read)
                        $remaining-=$read
                    }
                    # Includes zero-length entries. One extra decoded byte
                    # is evidence of mismatch, never a byte written to disk.
                    if($inputStream.ReadByte() -ne -1){throw 'ZIP extraction length mismatch.'}
                }finally{$inputStream.Dispose()}
                if($out.Length -ne $entries[$j.Rel].Length){throw 'ZIP extraction length mismatch.'}
                $out.Flush($true)
            }finally{$out.Dispose()}
        }
    }finally{$z.Dispose()}
    }finally{$zipStream.Dispose()}
    Assert-NoVr
    foreach($j in $journal){
        Assert-NoVr
        Assert-PlainPath ([IO.Path]::GetDirectoryName($j.Dest))
        if([bool](Test-Path -LiteralPath $j.Dest) -ne [bool]$j.Had){throw 'Destination appeared or disappeared during update.'}
        if($j.Had){Assert-PlainPath $j.Dest}
        $j.Attempted=$true
        if($j.Had){[IO.File]::Replace($j.Temp,$j.Dest,$j.Backup)}
        else{[IO.File]::Move($j.Temp,$j.Dest)}
        $j.Applied=$true
    }
    $committed=$true
}catch{
    $failure=$_.Exception.Message
    # Roll back every known change; even a failed replacement can create
    # a backup. Never discard such a backup on an uncertain path.
    for($i=$journal.Count-1;$i -ge 0;$i--){
        $j=$journal[$i]
        try{
            if([IO.File]::Exists($j.Backup)){
                if([IO.File]::Exists($j.Dest)){
                    if(Test-Path -LiteralPath $j.Rollback){throw 'Rollback name is occupied.'}
                    # WinPS 5.1 can coerce a null backup argument to an empty
                    # path. Use a uniquely reserved rollback copy explicitly.
                    [IO.File]::Replace($j.Backup,$j.Dest,$j.Rollback)
                }
                else{[IO.File]::Move($j.Backup,$j.Dest)}
            }elseif($j.Applied -and -not $j.Had){
                [IO.File]::Delete($j.Dest)
            }elseif($j.Attempted -and -not [IO.File]::Exists($j.Temp)){
                throw 'Replacement state is uncertain.'
            }
        }catch{$recovery=$true}
    }
}finally{
    try{
    if(-not $recovery){
        foreach($j in $journal){
            if($j.Prepared -and [IO.File]::Exists($j.Temp)){Remove-Item -LiteralPath $j.Temp -Force -ErrorAction SilentlyContinue}
            if($committed -and [IO.File]::Exists($j.Backup)){Remove-Item -LiteralPath $j.Backup -Force -ErrorAction SilentlyContinue}
            if([IO.File]::Exists($j.Rollback)){Remove-Item -LiteralPath $j.Rollback -Force -ErrorAction SilentlyContinue}
        }
        if(-not $committed){
            for($i=$created.Count-1;$i -ge 0;$i--){
                try{[IO.Directory]::Delete($created[$i],$false)}catch{}
            }
        }
        if($cleanupStage){Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue}
    }
    }finally{Exit-UpdateLocks $sessionLocks}
}
if($failure){
    Write-Output "UPDATE_FAILED: $failure"
    if($recovery){Write-Output 'RECOVERY_REQUIRED: update backups retained; do not restart.'}
    if(-not $NoRestart){
        Add-Type -AssemblyName System.Windows.Forms
        $msg=if($recovery){"Update failed. Backups retained. Do not start VRFusion until recovery."}else{"Update cancelled; previous files retained: $failure"}
        [void][System.Windows.Forms.MessageBox]::Show($msg,'VRFusion Update')
    }
}
if(-not $NoRestart -and -not $recovery -and $allowRestart -and (Test-Path -LiteralPath $exe)){
    Start-Process -FilePath $exe -WorkingDirectory $root
}
if($failure){exit 1}
Write-Output 'UPDATE_OK'
"#;

pub(crate) struct UpdateProbe {
    rx: Option<Receiver<Result<Option<ReleaseInfo>, ()>>>,
    install_rx: Option<Receiver<bool>>,
    install_handed_off:bool,
    portable_hint:Option<(PathBuf,Instant,bool)>,
    available: Option<ReleaseInfo>,
    next_check:Option<Instant>,
    pub(crate) check_failed:bool,
    pub(crate) checked:bool,
    pub(crate) failed: bool,
}
impl UpdateProbe {
    pub(crate) fn disabled() -> Self {
        Self{rx:None,install_rx:None,install_handed_off:false,portable_hint:None,available:None,next_check:None,check_failed:false,checked:false,failed:false}
    }
    pub(crate) fn start()->Self{
        let mut probe=Self::disabled();probe.check_again(Instant::now());probe
    }
    pub(crate) fn checking(&self)->bool{self.rx.is_some()}
    pub(crate) fn can_check(&self,now:Instant)->bool{
        !self.checking()&&!self.installing()&&self.next_check.is_none_or(|t|now>=t)
    }
    pub(crate) fn check_again(&mut self,now:Instant)->bool{
        self.check_again_with(now,|job|thread::Builder::new().name("vrfusion-update-check".into()).spawn(job).map(|_|()))
    }
    fn check_again_with(&mut self,now:Instant,spawn:impl FnOnce(Box<dyn FnOnce()+Send>)->std::io::Result<()>)->bool{
        if !self.can_check(now){return false;}
        self.next_check=Some(now+CHECK_COOLDOWN);self.check_failed=false;self.checked=false;
        let (tx,rx)=mpsc::channel();
        if spawn(Box::new(move||{let _=tx.send(fetch_latest_release());})).is_err(){
            self.check_failed=true;self.checked=true;return false;
        }
        self.rx=Some(rx);true
    }
    /// UI-only hint; expensive disk checks at most once per 5s/root.
    /// The actual install entry always checks the live path independently.
    pub(crate) fn portable_hint(&mut self,root:&std::path::Path,now:Instant)->bool{
        self.portable_hint_with(root,now,current_portable_install)
    }
    fn portable_hint_with(&mut self,root:&std::path::Path,now:Instant,probe:impl FnOnce(&std::path::Path)->bool)->bool{
        if let Some((cached,at,result))=&self.portable_hint{
            if cached==root && now.checked_duration_since(*at).is_some_and(|age|age<Duration::from_secs(5)){return *result;}
        }
        let result=probe(root);
        self.portable_hint=Some((root.to_owned(),now,result));result
    }
    pub(crate) fn installing(&self)->bool{self.install_handed_off||self.install_rx.is_some()}
    pub(crate) fn start_install(&mut self,asset:AssetInfo,root_dir:PathBuf,session_active:bool)->bool{
        if session_active||self.installing()||!current_portable_install(&root_dir){return false;}
        let Some(release)=self.available.as_ref().filter(|r|r.pc_asset.as_ref()==Some(&asset)) else{return false;};
        let tag=release.tag.clone();if !exact_asset(&asset,&tag){return false;}
        self.failed=false;
        let (tx,rx)=mpsc::channel();
        if thread::Builder::new().name("vrfusion-update-dl".into())
            .spawn(move||{let _=tx.send(download_and_launch_installer(asset,tag,root_dir));}).is_err(){self.failed=true;return false;}
        self.install_rx=Some(rx);true
    }
    pub(crate) fn poll_install_launched(&mut self)->bool{
        // Never allow new session/update commands between a successful
        // handoff and confirmed app exit; keep requesting Close every frame.
        if self.install_handed_off{return true;}
        if let Some(rx)=&self.install_rx{
            match rx.try_recv(){
                Ok(true)=>{self.install_rx=None;self.install_handed_off=true;return true;}
                Ok(false)|Err(TryRecvError::Disconnected)=>{self.install_rx=None;self.failed=true;}
                Err(TryRecvError::Empty)=>{}
            }
        }
        false
    }
    pub(crate) fn available(&mut self)->Option<&ReleaseInfo>{
        if let Some(rx)=&self.rx{
            match rx.try_recv(){
                Ok(Ok(info))=>{self.available=info;self.rx=None;self.checked=true;self.check_failed=false;}
                Ok(Err(()))|Err(TryRecvError::Disconnected)=>{self.rx=None;self.checked=true;self.check_failed=true;}
                Err(TryRecvError::Empty)=>{}
            }
        }
        self.available.as_ref()
    }
    #[cfg(test)]
    pub(crate) fn fixture_available(release:ReleaseInfo)->Self{
        let mut probe=Self::disabled();probe.available=Some(release);probe.checked=true;probe
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_handoff_stays_latched_until_app_exit(){
        let mut probe=UpdateProbe::disabled();
        let (tx,rx)=mpsc::channel();probe.install_rx=Some(rx);
        tx.send(true).unwrap();
        assert!(probe.poll_install_launched());
        assert!(probe.poll_install_launched());
        assert!(probe.installing()&&!probe.can_check(Instant::now()));
        let asset=AssetInfo{name:"synthetic".into(),url:"synthetic".into(),sha256:"a".repeat(64),size:1};
        assert!(!probe.start_install(asset,PathBuf::new(),false));
        // Failed handoff is retryable, but cannot undo a successful latch.
        let mut failed=UpdateProbe::disabled();
        let (tx,rx)=mpsc::channel();failed.install_rx=Some(rx);tx.send(false).unwrap();
        assert!(!failed.poll_install_launched()&&!failed.installing()&&failed.failed);
    }

    #[test]
    fn portable_hint_future_receipt_is_not_current(){
        let mut probe=UpdateProbe::disabled();let t=Instant::now();
        let root=std::path::Path::new("synthetic-root");
        assert!(probe.portable_hint_with(root,t+Duration::from_secs(2),|_|true));
        let mut calls=0;
        assert!(!probe.portable_hint_with(root,t,|_|{calls+=1;false}));
        assert_eq!(calls,1);
        assert!(!probe.portable_hint_with(root,t+Duration::from_secs(1),|_|panic!("cached")));
    }

    #[test]
    fn portable_hint_is_short_lived_and_root_specific(){
        let mut probe=UpdateProbe::disabled();let t=Instant::now();
        let a=std::path::Path::new("synthetic-root-a");let b=std::path::Path::new("synthetic-root-b");
        let mut calls=0;
        assert!(probe.portable_hint_with(a,t,|_|{calls+=1;true}));
        assert!(probe.portable_hint_with(a,t+Duration::from_secs(4),|_|panic!("cached")));
        assert!(!probe.portable_hint_with(a,t+Duration::from_secs(5),|_|{calls+=1;false}));
        assert!(!probe.portable_hint_with(a,t+Duration::from_secs(6),|_|panic!("cached")));
        assert!(probe.portable_hint_with(b,t+Duration::from_secs(6),|_|{calls+=1;true}));
        assert!(!probe.portable_hint_with(a,t+Duration::from_secs(6),|_|{calls+=1;false}));
        assert_eq!(calls,4);
    }

    #[test]
    fn redirect_headers_require_final_status_and_one_exact_allowed_https_location(){
        let signed="https://RELEASE-ASSETS.githubusercontent.com:443/path?x=a%2Bb&sig=%2F%3D%26";
        let headers=format!("HTTP/1.1 103 Early Hints\r\nLink: <x>\r\n\r\nHTTP/2 302\r\nlOcAtIoN: {signed}\r\n\r\n");
        assert_eq!(download_response(headers.as_bytes()),Some(DownloadResponse::Redirect(signed)));
        for code in [301,302,303,307,308]{
            let h=format!("HTTP/1.1 {code} Redirect\r\nLocation: {signed}\r\n\r\n");
            assert_eq!(download_response(h.as_bytes()),Some(DownloadResponse::Redirect(signed)));
        }
        for bad in [
            "/relative/path","//release-assets.githubusercontent.com/path","http://github.com/path",
            "https://github.com.evil.example/path","https://evil.example/path",
            "https://github.com:444/path","https://github.com:0443/path",
            "https://github.com@evil.example/path","https://x@github.com/path",
            "https://github.com/path#fragment","https://github.com/path x",
            "https://github.com/path\\x","https://github.com/path\tX",
        ]{
            assert!(!allowed_download_url(bad),"{bad}");
            let h=format!("HTTP/1.1 302 Found\r\nLocation: {bad}\r\n\r\n");
            assert!(download_response(h.as_bytes()).is_none(),"{bad}");
        }
        let mixed=format!("HTTP/2 302\r\nLocation: {signed}\r\nlocation: {signed}\r\n\r\n");
        assert!(download_response(mixed.as_bytes()).is_none());
        for malformed in [
            b"HTTP/2 302\r\n\r\n".as_slice(), b"HTTP/2 302\r\n Location: https://github.com/x\r\n\r\n",
            b"HTTP/2 200\r\nBad header: x\r\n\r\n", b"HTTP/2 200\n\n",
            b"HTTP/1.1 100 Continue\r\n\r\n", b"HTTP/1.1 101 Switching Protocols\r\n\r\n",
            b"HTTP/2 200\r\n\r\nHTTP/2 200\r\n\r\n", b"HTTP/2 206\r\n\r\n",
            b"HTTP/2 302\r\nLocation: https://github.com/x".as_slice(),
        ]{assert!(download_response(malformed).is_none(),"{malformed:?}");}
        assert_eq!(download_response(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/2 200\r\n\r\n"),Some(DownloadResponse::Complete));
        assert!(download_response(&vec![b'a';MAX_HEADER_BYTES+1]).is_none());
        assert!(!allowed_download_url(&format!("https://github.com/{}","a".repeat(MAX_DOWNLOAD_URL_BYTES))));
    }

    #[test]
    fn redirect_executor_preserves_signed_query_and_bounds_hops_loops_and_deadline(){
        use std::cell::Cell;
        let start="https://github.com/file";
        let next="https://objects.githubusercontent.com/cdn?x=%2B&sig=A%3D%3D";
        let t=Instant::now();
        let reply=|url:&str|format!("HTTP/2 302\r\nLocation: {url}\r\n\r\n").into_bytes();
        let mut calls=Vec::new();
        assert!(follow_download_redirects(start,t+Duration::from_secs(110),||t,|url,left|{
            assert_eq!(left,Duration::from_secs(110));
            calls.push(url.to_owned());
            Some(if url==start{reply(next)}else{b"HTTP/2 200\r\n\r\n".to_vec()})
        }));
        assert_eq!(calls,[start,next]);
        let mut count=0;
        assert!(!follow_download_redirects(start,t+Duration::from_secs(110),||t,|_,_|{count+=1;Some(reply(start))}));
        assert_eq!(count,1);
        count=0;
        assert!(!follow_download_redirects(start,t+Duration::from_secs(110),||t,|_,_|{
            count+=1;Some(reply(&format!("https://github.com/hop{count}")))
        }));
        assert_eq!(count,MAX_REDIRECTS+1);
        count=0;
        let clock=Cell::new(t);
        assert!(!follow_download_redirects(start,t+Duration::from_secs(110),||clock.get(),|_,_|{
            count+=1;clock.set(t+Duration::from_secs(110));Some(reply(next))
        }));
        assert_eq!(count,1);
        count=0;
        assert!(!follow_download_redirects(start,t+Duration::from_secs(110),||t,|_,_|{
            count+=1;Some(reply("https://unapproved.example/a"))
        }));
        assert_eq!(count,1);
        assert!(parse_semver("v02.2.1").is_none());
        assert!(parse_semver("2.02.1").is_none());
        assert_eq!(parse_semver("v2.0.1"),Some((2,0,1)));
        assert!(parse_semver("2147483648.0.0").is_none());
        assert!(parse_semver("2147483647.2147483647.2147483647").is_none()); // bare length 32
        assert_eq!(parse_semver("v2147483647.2147483647.214748364"),Some((2147483647,2147483647,214748364)));
    }

    #[test]
    fn selects_first_exact_tag_asset_and_rejects_duplicate_members() {
        let mk=|name:&str,url:&str,size:u64|format!(
            r#"{{"name":"{name}","browser_download_url":"{url}","digest":"sha256:{}","size":{size}}}"#,"a".repeat(64));
        let correct_name="VRFusion_PC_Binaries_v2.2.1.zip";
        let correct_url=format!("{DOWNLOAD_PREFIX}v2.2.1/{correct_name}");
        let wrong=mk("VRFusion_PC_Binaries_v2.2.2.zip",&correct_url,10);
        let wrong_url=mk(correct_name,&format!("{DOWNLOAD_PREFIX}v2.2.2/{correct_name}"),10);
        let first=mk(correct_name,&correct_url,11);
        let second=mk(correct_name,&correct_url,12);
        let release=|assets:&str|format!(r#"{{"assets":[{assets}],"tag_name":"v2.2.1","html_url":"{ALLOWED_RELEASE_PREFIX}tag/v2.2.1"}}"#);
        let info=parse_latest_release(&release(&format!("{wrong},{wrong_url},{first},{second}")),APP_VERSION).unwrap();
        assert_eq!(info.pc_asset.unwrap().size,11);
        for duplicate in [
            first.replacen(r#""name":"#,r#""name":"bad","name":"#,1),
            first.replacen(r#""digest":"#,r#""digest":null,"digest":"#,1),
            first.replacen(r#""size":"#,r#""size":1,"size":"#,1),
            first.replacen(r#""browser_download_url":"#,r#""browser_download_url":"https://invalid/","browser_download_url":"#,1),
        ] {assert!(parse_latest_release(&release(&duplicate),APP_VERSION).is_none());}
        assert!(parse_latest_release(&release(&first).replacen(r#""assets":"#,r#""assets":[],"assets":"#,1),APP_VERSION).is_none());
        assert!(parse_latest_release(&release(&wrong),APP_VERSION).unwrap().pc_asset.is_none());
        assert!(parse_latest_release(&release(&first).replace("tag/v2.2.1","tag/v2.2.2"),APP_VERSION).is_none());
    }

    #[test]
    fn check_retry_is_bounded_even_on_spawn_failure_without_network() {
        let mut probe=UpdateProbe::disabled();let now=Instant::now();
        let mut attempts=0;
        let mut fail=|job:Box<dyn FnOnce()+Send>|{
            attempts+=1;drop(job);Err(std::io::Error::other("synthetic"))
        };
        assert!(!probe.check_again_with(now,&mut fail));
        assert!(probe.checked&&probe.check_failed&&!probe.checking());
        assert!(!probe.check_again_with(now+Duration::from_secs(59),&mut fail));
        assert!(!probe.check_again_with(now+CHECK_COOLDOWN,&mut fail));
        assert_eq!(attempts,2);
    }

    #[test]
    fn parses_valid_newer_release_and_ignores_nested_fake_tags() {
        let json = r#"{
            "draft": false,
            "prerelease": false,
            "body": "mention \"tag_name\": \"v99.0.0\" and \"html_url\": \"https://evil.example/\"",
            "author": {"tag_name": "v88.0.0", "html_url": "https://evil.example/a"},
            "assets": [{"name": "VRFusion_PC_Binaries_v2.2.1.zip", "size": 12345, "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "browser_download_url": "https://github.com/MishkaTeva/VRFusion/releases/download/v2.2.1/VRFusion_PC_Binaries_v2.2.1.zip"}],
            "tag_name": "v2.2.1",
            "html_url": "https:\/\/github.com\/MishkaTeva\/VRFusion\/releases\/tag\/v2.2.1"
        }"#;
        let info = parse_latest_release(json, "2.2.0").expect("should detect v2.2.1");
        assert_eq!(info.tag, "v2.2.1");
        assert_eq!(info.version, (2, 2, 1));
        assert_eq!(
            info.url,
            "https://github.com/MishkaTeva/VRFusion/releases/tag/v2.2.1"
        );
        let asset = info.pc_asset.expect("expected PC zip asset");
        assert_eq!(asset.size, 12345);
        assert_eq!(asset.sha256.len(), 64);
    }

    #[test]
    fn near_limit_unicode_release_body_preserves_actual_release_parse() {
        let prefix = r#"{"body":""#;
        let suffix = format!(r#"","tag_name":"v2.2.1","html_url":"{ALLOWED_RELEASE_PREFIX}tag/v2.2.1","draft":false,"prerelease":false}}"#);
        let mixed = "\u{e9}\u{4e2d}\u{1f600}";
        let room = MAX_RESPONSE_BYTES - prefix.len() - suffix.len();
        let json = format!("{prefix}{}{padding}{suffix}", mixed.repeat(room / mixed.len()),
            padding = "x".repeat(room % mixed.len()));
        assert_eq!(json.len(), MAX_RESPONSE_BYTES);
        let baseline = parse_release_response(&format!("{prefix}{suffix}")).unwrap();
        assert_eq!(parse_release_response(&json), Some(baseline));
        assert!(parse_release_response(&(json + " ")).is_none());
    }

    #[test]
    fn unicode_scalar_capture_skip_and_malformed_strings() {
        let mixed = "\u{e9}\u{4e2d}\u{1f600}";
        let raw = format!(r#""{mixed}\uD83D\uDE00\n""#);
        let mut cursor = JsonCursor::new(&raw);
        assert_eq!(cursor.read_string(true), Some(Some(format!("{mixed}\u{1f600}\n"))));
        assert_eq!(cursor.pos, raw.len());
        let mut cursor = JsonCursor::new(&raw);
        assert_eq!(cursor.read_string(false), Some(None));
        assert_eq!(cursor.pos, raw.len());
        // The production entry point captures keys, skips unknown values,
        // and must still decode subsequent known escaped keys correctly.
        let json = format!(r#"{{"{mixed}":{raw},"tag_\u006eame":"v2.2.1","html_url":"{ALLOWED_RELEASE_PREFIX}tag/v2.2.1"}}"#);
        assert_eq!(parse_release_response(&json).unwrap().tag, "v2.2.1");
        for malformed in [r#"\uD83D"#, r#"\uDE00"#, r#"\uD83D\u0041"#, r#"\q"#, "\u{001f}"] {
            let json = format!(r#"{{"body":"{mixed}{malformed}","tag_name":"v2.2.1","html_url":"{ALLOWED_RELEASE_PREFIX}tag/v2.2.1"}}"#);
            assert!(parse_release_response(&json).is_none());
        }
        assert!(parse_release_response(&format!(r#"{{"body":"{mixed}"#)).is_none());
        // Input normally comes from &str; exercise the checked scalar bounds
        // directly with invalid bytes as well (truncation, continuation, overlong,
        // UTF-8 surrogate and out-of-range scalar).
        for bytes in [&b"\"\xc2"[..], &b"\"\x80\""[..], &b"\"\xc0\x80\""[..],
            &b"\"\xed\xa0\x80\""[..], &b"\"\xf4\x90\x80\x80\""[..]] {
            let mut cursor = JsonCursor { bytes, pos: 0 };
            assert_eq!(cursor.read_string(true), None);
        }
    }

    #[test]
    fn compares_semver_numerically_and_rejects_same_or_older() {
        assert!(parse_latest_release(
            r#"{"tag_name":"v2.10.0","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/v2.10.0"}"#,
            "2.2.0"
        )
        .is_some());
        for older_or_same in ["v2.2.0", "2.2.0", "v2.1.9", "v1.99.99"] {
            let json = format!(
                r#"{{"tag_name":"{older_or_same}","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/{older_or_same}"}}"#
            );
            assert!(parse_latest_release(&json, "2.2.0").is_none(), "{older_or_same}");
        }
        assert!(parse_semver("v2.2.0-rc1").is_none());
        assert!(parse_semver("v2.2").is_none());
        assert!(parse_semver("v999999999999.0.0").is_none());
    }

    #[test]
    fn rejects_draft_prerelease_malformed_duplicate_and_unsafe_urls() {
        let cases = [
            r#"{"draft":true,"prerelease":false,"tag_name":"v3.0.0","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0"}"#,
            r#"{"draft":false,"prerelease":true,"tag_name":"v3.0.0","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0"}"#,
            r#"{"draft":"false","tag_name":"v3.0.0","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0"}"#,
            r#"{"tag_name":"v3.0.0","tag_name":"v3.0.1","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0"}"#,
            r#"{"tag_name":"v3.0.0","html_url":"https://evil.example/VRFusion/releases/tag/v3.0.0"}"#,
            r#"{"tag_name":"v3.0.0","html_url":"http://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0"}"#,
            r#"{"tag_name":"v3.0.0","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0&calc"}"#,
            r#"{"tag_name":"v3.0.0","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/../v3.0.0"}"#,
            r#"{"tag_name":"v3.0.0","html_url":"https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0"} trailing"#,
        ];
        for json in cases {
            assert!(parse_latest_release(json, "2.2.0").is_none(), "{json}");
        }
        assert!(!valid_release_url(
            "https://github.com/MishkaTeva/VRFusion/releases/"
        ));
        assert!(!valid_release_url(
            "https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0?x=1"
        ));
        assert!(!valid_release_url(
            "https://github.com/MishkaTeva/VRFusion/releases/tag/v3.0.0\n"
        ));
    }
}
