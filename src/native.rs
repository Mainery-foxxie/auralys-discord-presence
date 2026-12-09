//! Windows integration for the presence worker; no live integration runs in the tests.

use std::env;
use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_MORE_DATA,
    GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, ReadFile, WriteFile,
};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{GetNamedPipeServerProcessId, PeekNamedPipe};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::GetUserNameW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
};

const APPLICATION_ID: &str = "1129859263741837373";
const IPC_LIMIT: usize = 1024 * 1024;
const HTTP_LIMIT: usize = 2 * 1024 * 1024;
const READ_BLOCK: usize = 65536;
const IPC_TIMEOUT: Duration = Duration::from_secs(5);
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36";

struct Handle(HANDLE);

impl Handle {
    fn new(raw: HANDLE, operation: &str) -> Result<Self, String> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            Err(last_error(operation))
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this private owner contains one valid handle and closes it exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

fn last_error(operation: &str) -> String {
    format!("{operation}: {}", io::Error::last_os_error())
}

fn error_code(operation: &str, code: u32) -> String {
    format!("{operation}: {}", io::Error::from_raw_os_error(code as i32))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_os(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut units: Vec<u16> = text.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "embedded NUL"));
    }
    units.push(0);
    Ok(units)
}

fn path_key(path: &Path) -> Option<String> {
    path.to_str()
        .map(|text| text.replace('/', "\\").to_lowercase())
}

fn discord_path_matches(path: &Path, phoenix: &Path) -> bool {
    if !path.is_absolute()
        || !phoenix.is_absolute()
        || path
            .components()
            .chain(phoenix.components())
            .any(|part| part == Component::ParentDir)
    {
        return false;
    }
    let (Some(candidate), Some(expected)) = (path_key(path), path_key(phoenix)) else {
        return false;
    };
    if candidate == expected {
        return true;
    }
    // The caller supplies LocalAppData/DiscordPhoenix/app/Discord.exe.
    let Some(local_root) = phoenix.ancestors().nth(3).and_then(path_key) else {
        return false;
    };
    let Some(relative) = candidate.strip_prefix(&format!("{local_root}\\")) else {
        return false;
    };
    let mut parts = relative.split('\\');
    let (Some(install), Some(version), Some(filename), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let expected_filename = match install {
        "discord" => "discord.exe",
        "discordcanary" => "discordcanary.exe",
        "discordptb" => "discordptb.exe",
        _ => return false,
    };
    version.starts_with("app-") && version.len() > 4 && filename == expected_filename
}

fn process_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: only query access is requested; the returned handle is immediately owned.
    let process = Handle::new(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) },
        "OpenProcess",
    )
    .ok()?;
    let mut buffer = vec![0_u16; 32768];
    let mut size = buffer.len() as u32;
    // SAFETY: the writable buffer has the advertised capacity; process remains open.
    if unsafe { QueryFullProcessImageNameW(process.0, 0, buffer.as_mut_ptr(), &mut size) } == 0 {
        return None;
    }
    let path = buffer.get(..size as usize)?;
    Some(PathBuf::from(OsString::from_wide(path)))
}

struct WindowSearch {
    executable: String,
    title: Option<String>,
}

unsafe extern "system" fn visit_window(hwnd: HWND, parameter: LPARAM) -> i32 {
    // SAFETY: EnumWindows invokes this synchronously with the live WindowSearch pointer.
    let search = unsafe { &mut *(parameter as *mut WindowSearch) };
    let mut class = [0_u16; 256];
    // SAFETY: hwnd comes from EnumWindows and class is a writable 256-element buffer.
    let count = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    if count <= 0 || String::from_utf16_lossy(&class[..count as usize]) != "SunAwtFrame" {
        return 1;
    }
    // SAFETY: reading a top-level window's title does not require visibility or activation.
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    let mut title = vec![0_u16; length.saturating_add(1).clamp(1, 1024) as usize];
    // SAFETY: the buffer includes space for the terminator and stays live throughout the call.
    let count = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
    if count <= 0 {
        return 1;
    }
    let title = String::from_utf16_lossy(&title[..count as usize]);
    if title == "PopupMessageWindow" || title == "Auralys" {
        return 1;
    }
    let mut pid = 0;
    // SAFETY: pid is a valid output pointer and hwnd is supplied by EnumWindows.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if process_path(pid).and_then(|path| path_key(&path)).as_ref() == Some(&search.executable) {
        search.title = Some(title);
        return 0;
    }
    1
}

pub fn current_title(auralys: &Path) -> Option<String> {
    let mut search = WindowSearch {
        executable: path_key(auralys)?,
        title: None,
    };
    // SAFETY: search remains live until synchronous enumeration and its callbacks finish.
    unsafe {
        EnumWindows(
            Some(visit_window),
            &mut search as *mut WindowSearch as LPARAM,
        )
    };
    search.title
}

fn stop_event_name() -> Result<Vec<u16>, String> {
    // Match getpass.getuser's environment-variable precedence, including empty values.
    let username = ["LOGNAME", "USER", "LNAME", "USERNAME"]
        .into_iter()
        .find_map(|key| env::var_os(key).filter(|value| !value.is_empty()));
    let username = match username {
        Some(value) => value,
        None => {
            let mut buffer = [0_u16; 257];
            let mut size = buffer.len() as u32;
            // SAFETY: buffer has the specified capacity; size is a valid in/out pointer.
            if unsafe { GetUserNameW(buffer.as_mut_ptr(), &mut size) } == 0 {
                return Err(last_error("GetUserNameW"));
            }
            let count = size.saturating_sub(1) as usize;
            let units = buffer
                .get(..count)
                .ok_or("Invalid Windows username length")?;
            OsString::from_wide(units)
        }
    };
    let mut name = OsString::from("Local\\AuralysDiscordPresence-");
    name.push(username);
    wide_os(&name).map_err(|error| error.to_string())
}

pub struct StopEvent(Handle);

impl StopEvent {
    pub fn acquire() -> Result<Option<Self>, String> {
        let name = stop_event_name()?;
        // SAFETY: name is terminated; no attributes, inheritance or initial signal are requested.
        let raw = unsafe { CreateEventW(null(), 1, 0, name.as_ptr()) };
        // SAFETY: read immediately after CreateEventW, before any other Windows call.
        let code = unsafe { GetLastError() };
        let handle = Handle::new(raw, "CreateEventW")?;
        if code == ERROR_ALREADY_EXISTS {
            return Ok(None);
        }
        Ok(Some(Self(handle)))
    }

    pub fn wait(&self, millis: u32) -> bool {
        // SAFETY: this owner keeps the event open for the complete wait.
        unsafe { WaitForSingleObject(self.0.0, millis) == WAIT_OBJECT_0 }
    }
}

pub fn request_stop() -> Result<(), String> {
    let name = stop_event_name()?;
    // SAFETY: name is terminated and the returned handle is owned below.
    let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if raw.is_null() {
        // SAFETY: no intervening Windows call has changed the open error.
        let code = unsafe { GetLastError() };
        return if code == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(error_code("OpenEventW", code))
        };
    }
    let event = Handle::new(raw, "OpenEventW")?;
    // SAFETY: event is an owned event handle opened with EVENT_MODIFY_STATE.
    if unsafe { SetEvent(event.0) } == 0 {
        return Err(last_error("SetEvent"));
    }
    Ok(())
}

pub fn attach_console() {
    let streams = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
    // SAFETY: these are borrowed process handles; restoring inherited pipes preserves redirection.
    unsafe {
        let inherited = streams.map(|stream| GetStdHandle(stream));
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            for (stream, handle) in streams.into_iter().zip(inherited) {
                if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                    SetStdHandle(stream, handle);
                }
            }
        }
    }
}

fn encode_frame(opcode: u32, payload: &Value) -> Result<Vec<u8>, String> {
    let raw = serde_json::to_vec(payload).map_err(|error| error.to_string())?;
    if raw.len() > IPC_LIMIT {
        return Err("Discord IPC frame is too large".into());
    }
    let mut frame = Vec::with_capacity(8 + raw.len());
    frame.extend_from_slice(&opcode.to_le_bytes());
    frame.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    frame.extend_from_slice(&raw);
    Ok(frame)
}

fn take_frames(buffer: &mut Vec<u8>) -> Result<Vec<(u32, Value)>, String> {
    let mut frames = Vec::new();
    let mut consumed = 0;
    while buffer.len() - consumed >= 8 {
        let header = &buffer[consumed..consumed + 8];
        let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if length > IPC_LIMIT {
            return Err("Discord IPC frame is too large".into());
        }
        let end = consumed + 8 + length;
        if buffer.len() < end {
            break;
        }
        let payload = serde_json::from_slice(&buffer[consumed + 8..end])
            .map_err(|error| format!("Invalid Discord IPC JSON: {error}"))?;
        frames.push((opcode, payload));
        consumed = end;
    }
    if consumed != 0 {
        buffer.drain(..consumed);
    }
    Ok(frames)
}

fn remaining(deadline: Instant) -> Result<Duration, String> {
    let duration = deadline.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        Err("Discord did not acknowledge the activity within five seconds".into())
    } else {
        Ok(duration)
    }
}

enum Transfer<'a> {
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

unsafe fn cancel_and_drain(pipe: HANDLE, operation: *const OVERLAPPED) {
    let mut count = 0;
    // SAFETY: the caller keeps the pipe, event, OVERLAPPED and I/O buffer alive until this
    // terminal wait finishes, including a cancellation racing with normal completion.
    unsafe {
        CancelIoEx(pipe, operation);
        GetOverlappedResult(pipe, operation, &mut count, 1);
    }
}

pub struct DiscordIPC {
    handle: Handle,
    buffer: Vec<u8>,
}

impl DiscordIPC {
    pub fn connect(discord: &Path) -> Result<Self, String> {
        for index in 0..10 {
            let name = wide(&format!(r"\\.\pipe\discord-ipc-{index}"));
            // SAFETY: the name is terminated; the pipe is exclusively owned and uses overlapped I/O.
            let raw = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    null_mut(),
                )
            };
            if raw == INVALID_HANDLE_VALUE || raw.is_null() {
                continue;
            }
            let handle = Handle::new(raw, "CreateFileW")?;
            let mut pid = 0;
            // SAFETY: the pipe remains open and pid is a valid output pointer.
            if unsafe { GetNamedPipeServerProcessId(handle.0, &mut pid) } == 0
                || !process_path(pid).is_some_and(|path| discord_path_matches(&path, discord))
            {
                continue;
            }
            let mut rpc = Self {
                handle,
                buffer: Vec::new(),
            };
            rpc.send(
                0,
                &json!({"v": 1, "client_id": APPLICATION_ID}),
                Instant::now() + IPC_TIMEOUT,
            )?;
            rpc.wait_for(|reply| reply.get("evt").and_then(Value::as_str) == Some("READY"))?;
            return Ok(rpc);
        }
        Err("Discord is not running or its local connection is busy".into())
    }

    fn transfer(&self, mut buffer: Transfer<'_>, deadline: Instant) -> Result<usize, String> {
        remaining(deadline)?;
        let (length, reading) = match &buffer {
            Transfer::Read(bytes) => (bytes.len(), true),
            Transfer::Write(bytes) => (bytes.len(), false),
        };
        let length = u32::try_from(length).map_err(|_| "Discord IPC transfer is too large")?;
        // SAFETY: this unnamed manual-reset event is immediately placed in an owner.
        let event = Handle::new(
            unsafe { CreateEventW(null(), 1, 0, null()) },
            "CreateEventW",
        )?;
        let mut operation = OVERLAPPED {
            hEvent: event.0,
            ..OVERLAPPED::default()
        };
        let operation_ptr = &raw mut operation;
        // SAFETY: each variant retains the appropriate exclusive/shared buffer borrow. The event,
        // operation and buffer all stay alive until completion or cancel_and_drain below.
        let started = unsafe {
            match &mut buffer {
                Transfer::Read(bytes) => ReadFile(
                    self.handle.0,
                    bytes.as_mut_ptr(),
                    length,
                    null_mut(),
                    operation_ptr,
                ),
                Transfer::Write(bytes) => WriteFile(
                    self.handle.0,
                    bytes.as_ptr(),
                    length,
                    null_mut(),
                    operation_ptr,
                ),
            }
        };
        if started == 0 {
            // SAFETY: read the I/O initiation error before issuing another Windows call.
            let code = unsafe { GetLastError() };
            if code == ERROR_IO_PENDING {
                let timeout = deadline.saturating_duration_since(Instant::now());
                let millis = if timeout.is_zero() {
                    0
                } else {
                    timeout.as_millis().clamp(1, u32::MAX as u128) as u32
                };
                // SAFETY: event and all operation storage remain owned throughout the wait.
                let wait = unsafe { WaitForSingleObject(event.0, millis) };
                if wait != WAIT_OBJECT_0 {
                    let error = if wait == WAIT_TIMEOUT {
                        "Discord IPC transfer timed out".to_owned()
                    } else {
                        last_error("WaitForSingleObject")
                    };
                    // SAFETY: the operation, buffer, event and pipe remain live during cancellation.
                    unsafe { cancel_and_drain(self.handle.0, operation_ptr) };
                    return Err(error);
                }
            } else if !(reading && code == ERROR_MORE_DATA) {
                return Err(error_code("Discord IPC transfer", code));
            }
        }
        let mut count = 0;
        // SAFETY: initiation completed immediately or the completion event has signalled.
        let completed = unsafe { GetOverlappedResult(self.handle.0, operation_ptr, &mut count, 0) };
        if completed == 0 {
            // SAFETY: read the completion error before any further Windows call.
            let code = unsafe { GetLastError() };
            if !(reading && code == ERROR_MORE_DATA) {
                // SAFETY: reap even an unexpected incomplete result before releasing I/O storage.
                unsafe { cancel_and_drain(self.handle.0, operation_ptr) };
                return Err(error_code("GetOverlappedResult", code));
            }
        }
        if count > length {
            return Err("Invalid Discord IPC transfer length".into());
        }
        Ok(count as usize)
    }

    fn send(&self, opcode: u32, payload: &Value, deadline: Instant) -> Result<(), String> {
        let frame = encode_frame(opcode, payload)?;
        let mut offset = 0;
        while offset < frame.len() {
            let count = self.transfer(Transfer::Write(&frame[offset..]), deadline)?;
            if count == 0 {
                return Err("Incomplete Discord IPC write".into());
            }
            offset += count;
        }
        Ok(())
    }

    fn poll_until(&mut self, deadline: Instant) -> Result<Vec<Value>, String> {
        remaining(deadline)?;
        let mut available = 0;
        // SAFETY: the pipe is owned and available is a valid output pointer; no data is consumed.
        if unsafe {
            PeekNamedPipe(
                self.handle.0,
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        } == 0
        {
            return Err(last_error("PeekNamedPipe"));
        }
        if available != 0 {
            let room = (IPC_LIMIT + 8).saturating_sub(self.buffer.len());
            let length = (available as usize).min(READ_BLOCK).min(room);
            if length == 0 {
                return Err("Discord IPC frame is too large".into());
            }
            let mut block = vec![0_u8; length];
            let count = self.transfer(Transfer::Read(&mut block), deadline)?;
            if count == 0 {
                return Err("Discord IPC closed".into());
            }
            self.buffer.extend_from_slice(&block[..count]);
        }
        let frames = take_frames(&mut self.buffer)?;
        let mut replies = Vec::new();
        for (opcode, payload) in frames {
            remaining(deadline)?;
            match opcode {
                3 => self.send(4, &payload, deadline)?,
                2 => return Err("Discord closed the activity connection".into()),
                1 => {
                    if !payload.is_object() {
                        return Err("Invalid Discord IPC response".into());
                    }
                    if payload.get("evt").and_then(Value::as_str) == Some("ERROR") {
                        let message = match payload.get("data").and_then(|data| data.get("message"))
                        {
                            Some(Value::String(message)) => message.clone(),
                            Some(message) => message.to_string(),
                            None => "unknown error".into(),
                        };
                        return Err(format!("Discord rejected the activity: {message}"));
                    }
                    replies.push(payload);
                }
                _ => {}
            }
        }
        remaining(deadline)?;
        Ok(replies)
    }

    pub fn poll(&mut self) -> Result<(), String> {
        self.poll_until(Instant::now() + IPC_TIMEOUT).map(|_| ())
    }

    fn wait_for(&mut self, predicate: impl Fn(&Value) -> bool) -> Result<Value, String> {
        let deadline = Instant::now() + IPC_TIMEOUT;
        loop {
            for reply in self.poll_until(deadline)? {
                if predicate(&reply) {
                    return Ok(reply);
                }
            }
            thread::sleep(remaining(deadline)?.min(Duration::from_millis(50)));
        }
    }

    pub fn publish(&mut self, activity: &Value) -> Result<Value, String> {
        static NEXT_NONCE: AtomicU64 = AtomicU64::new(0);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos() as u64;
        // Nonces correlate replies; a process/time prefix and counter need no random dependency.
        let nonce = format!(
            "{:016x}{:016x}",
            timestamp ^ ((std::process::id() as u64) << 32),
            NEXT_NONCE.fetch_add(1, Ordering::Relaxed)
        );
        self.send(
            1,
            &json!({"cmd": "SET_ACTIVITY", "args": {"pid": std::process::id(), "activity": activity}, "nonce": nonce}),
            Instant::now() + IPC_TIMEOUT,
        )?;
        let reply =
            self.wait_for(|item| item.get("nonce").and_then(Value::as_str) == Some(&nonce))?;
        if reply.get("cmd").and_then(Value::as_str) != Some("SET_ACTIVITY") {
            return Err("Unexpected Discord acknowledgement".into());
        }
        Ok(match reply.get("data") {
            Some(data) => data.clone(),
            None => Value::Null,
        })
    }
}

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn new(raw: *mut c_void, operation: &str) -> Result<Self, String> {
        if raw.is_null() {
            Err(last_error(operation))
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        // SAFETY: this owner contains a synchronous WinHTTP handle and closes it exactly once.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

pub fn catalog_request(body: &Value) -> Result<Value, String> {
    let body = serde_json::to_vec(body).map_err(|error| error.to_string())?;
    let body_length = u32::try_from(body.len()).map_err(|_| "Catalog request is too large")?;
    let agent = wide(USER_AGENT);
    // SAFETY: all strings are terminated; synchronous mode uses Windows proxy and TLS validation.
    let session = HttpHandle::new(
        unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        },
        "WinHttpOpen",
    )?;
    // SAFETY: the synchronous session remains owned for these per-stage timeout settings.
    if unsafe { WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 4000) } == 0 {
        return Err(last_error("WinHttpSetTimeouts"));
    }
    let host = wide("music.youtube.com");
    // SAFETY: host is terminated, the parent session stays open, and port 443 is fixed.
    let connection = HttpHandle::new(
        unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) },
        "WinHttpConnect",
    )?;
    let method = wide("POST");
    let path = wide("/youtubei/v1/search?prettyPrint=false");
    // SAFETY: strings are terminated, optional pointers are null, and HTTPS is mandatory.
    let request = HttpHandle::new(
        unsafe {
            WinHttpOpenRequest(
                connection.0,
                method.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            )
        },
        "WinHttpOpenRequest",
    )?;
    let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    // SAFETY: policy is a live DWORD; rejecting redirects keeps this request on its fixed host.
    if unsafe {
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            &policy as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        )
    } == 0
    {
        return Err(last_error("WinHttpSetOption"));
    }
    let headers = wide("Content-Type: application/json\r\n");
    // SAFETY: headers and body have the advertised lengths and remain live through the response.
    if unsafe {
        WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            body.as_ptr() as *const c_void,
            body_length,
            body_length,
            0,
        )
    } == 0
    {
        return Err(last_error("WinHttpSendRequest"));
    }
    // SAFETY: request is a live synchronous request; the reserved pointer must be null.
    if unsafe { WinHttpReceiveResponse(request.0, null_mut()) } == 0 {
        return Err(last_error("WinHttpReceiveResponse"));
    }
    let mut status = 0_u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: numeric status fits the provided DWORD buffer; unused optional pointers are null.
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut u32 as *mut c_void,
            &mut size,
            null_mut(),
        )
    } == 0
    {
        return Err(last_error("WinHttpQueryHeaders"));
    }
    if !(200..300).contains(&status) {
        return Err(format!("Catalog returned HTTP {status}"));
    }
    let mut response = Vec::new();
    let mut block = vec![0_u8; READ_BLOCK];
    // Match Python's response.read(2 MiB): parse only that bounded prefix.
    while response.len() < HTTP_LIMIT {
        let room = HTTP_LIMIT - response.len();
        let length = block.len().min(room);
        let mut count = 0;
        // SAFETY: the writable buffer is at least length bytes and count is a live output.
        if unsafe {
            WinHttpReadData(
                request.0,
                block.as_mut_ptr() as *mut c_void,
                length as u32,
                &mut count,
            )
        } == 0
        {
            return Err(last_error("WinHttpReadData"));
        }
        if count == 0 {
            break;
        }
        if count as usize > length {
            return Err("Invalid catalog response length".into());
        }
        response.extend_from_slice(&block[..count as usize]);
    }
    serde_json::from_slice(&response).map_err(|error| format!("Invalid catalog JSON: {error}"))
}

pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::ERROR_PIPE_CONNECTED;
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    fn test_pipe() -> Result<(Handle, DiscordIPC), String> {
        static NEXT_PIPE: AtomicU64 = AtomicU64::new(0);
        let name = wide(&format!(
            r"\\.\pipe\AuralysPresenceTest-{}-{}",
            std::process::id(),
            NEXT_PIPE.fetch_add(1, Ordering::Relaxed)
        ));
        // SAFETY: the unique test pipe has a terminated name and is immediately owned.
        let server = Handle::new(
            unsafe {
                CreateNamedPipeW(
                    name.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_WAIT,
                    1,
                    READ_BLOCK as u32,
                    READ_BLOCK as u32,
                    0,
                    null(),
                )
            },
            "CreateNamedPipeW",
        )?;
        // SAFETY: open only the unique test server, keeping both endpoints owned.
        let client = Handle::new(
            unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    null_mut(),
                )
            },
            "CreateFileW",
        )?;
        // SAFETY: the synchronous server already has a connected client, so this cannot wait.
        if unsafe { ConnectNamedPipe(server.0, null_mut()) } == 0 {
            // SAFETY: capture the connection result before any other Windows call.
            let code = unsafe { GetLastError() };
            if code != ERROR_PIPE_CONNECTED {
                return Err(error_code("ConnectNamedPipe", code));
            }
        }
        Ok((
            server,
            DiscordIPC {
                handle: client,
                buffer: Vec::new(),
            },
        ))
    }

    fn server_write(server: &Handle, bytes: &[u8]) -> Result<(), String> {
        let mut count = 0;
        // SAFETY: this synchronous test endpoint writes a live slice smaller than its pipe buffer.
        if unsafe {
            WriteFile(
                server.0,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut count,
                null_mut(),
            )
        } == 0
        {
            return Err(last_error("WriteFile"));
        }
        assert_eq!(count as usize, bytes.len());
        Ok(())
    }

    #[test]
    fn timed_out_read_is_reaped_before_buffer_reuse() -> Result<(), String> {
        let (server, client) = test_pipe()?;
        let mut bytes = [0_u8; 4];
        let result = client.transfer(
            Transfer::Read(&mut bytes),
            Instant::now() + Duration::from_millis(25),
        );
        assert!(result.is_err_and(|error| error.contains("timed out")));
        server_write(&server, b"next")?;
        assert_eq!(
            client.transfer(Transfer::Read(&mut bytes), Instant::now() + IPC_TIMEOUT)?,
            bytes.len()
        );
        assert_eq!(&bytes, b"next");
        Ok(())
    }

    #[test]
    fn pipe_fragmentation_ping_and_close() -> Result<(), String> {
        let (server, mut client) = test_pipe()?;
        let ping = json!({"ping": "🎵"});
        let frame = encode_frame(3, &ping)?;
        server_write(&server, &frame[..5])?;
        client.poll()?;
        assert_eq!(client.buffer, frame[..5]);
        server_write(&server, &frame[5..])?;
        client.poll()?;
        assert!(client.buffer.is_empty());
        let mut reply = [0_u8; 128];
        let mut count = 0;
        // SAFETY: client.poll synchronously finished its pong write; reply is a live buffer.
        if unsafe {
            ReadFile(
                server.0,
                reply.as_mut_ptr(),
                reply.len() as u32,
                &mut count,
                null_mut(),
            )
        } == 0
        {
            return Err(last_error("ReadFile"));
        }
        let mut reply = reply[..count as usize].to_vec();
        assert_eq!(take_frames(&mut reply)?, vec![(4, ping)]);
        server_write(&server, &encode_frame(2, &json!({}))?)?;
        assert!(
            client
                .poll()
                .is_err_and(|error| error.contains("Discord closed"))
        );
        Ok(())
    }

    #[test]
    fn pipe_rejects_error_and_non_object_responses() -> Result<(), String> {
        for payload in [
            json!({"evt": "ERROR", "data": {"message": "test rejection"}}),
            json!([]),
        ] {
            let (server, mut client) = test_pipe()?;
            server_write(&server, &encode_frame(1, &payload)?)?;
            let result = client.poll();
            assert!(result.is_err_and(|error| {
                if payload.is_object() {
                    error.contains("test rejection")
                } else {
                    error.contains("Invalid Discord IPC response")
                }
            }));
        }
        Ok(())
    }

    #[test]
    fn multiple_frames_and_unicode() -> Result<(), String> {
        let reply = json!({"evt": "READY", "text": "Björk 🎵"});
        let ping = json!({"ping": 42});
        let mut bytes = encode_frame(1, &reply)?;
        bytes.extend(encode_frame(3, &ping)?);
        assert_eq!(take_frames(&mut bytes)?, vec![(1, reply), (3, ping)]);
        assert!(bytes.is_empty());
        Ok(())
    }

    #[test]
    fn fragmented_header_and_body() -> Result<(), String> {
        let payload = json!({"details": "歌曲 🎶", "nonce": "fragmented"});
        let frame = encode_frame(1, &payload)?;
        let mut pending = Vec::new();
        for (index, byte) in frame.iter().enumerate() {
            pending.push(*byte);
            let frames = take_frames(&mut pending)?;
            if index + 1 == frame.len() {
                assert_eq!(frames, vec![(1, payload.clone())]);
                assert!(pending.is_empty());
            } else {
                assert!(frames.is_empty());
                assert_eq!(pending, frame[..=index]);
            }
        }
        Ok(())
    }

    #[test]
    fn preserves_partial_following_frame() -> Result<(), String> {
        let first = json!({"nonce": "first"});
        let second = json!({"nonce": "second"});
        let next = encode_frame(1, &second)?;
        let mut bytes = encode_frame(1, &first)?;
        bytes.extend_from_slice(&next[..10]);
        assert_eq!(take_frames(&mut bytes)?, vec![(1, first)]);
        assert_eq!(bytes, next[..10]);
        bytes.extend_from_slice(&next[10..]);
        assert_eq!(take_frames(&mut bytes)?, vec![(1, second)]);
        assert!(bytes.is_empty());
        Ok(())
    }

    #[test]
    fn rejects_oversized_header_before_body() {
        let mut bytes = 1_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&((IPC_LIMIT + 1) as u32).to_le_bytes());
        assert_eq!(
            take_frames(&mut bytes),
            Err("Discord IPC frame is too large".into())
        );
    }

    #[test]
    fn rejects_invalid_utf8_json_and_empty_payload() {
        for payload in [&b"\"\xff\""[..], &b"{"[..], &b""[..]] {
            let mut bytes = 1_u32.to_le_bytes().to_vec();
            bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            bytes.extend_from_slice(payload);
            assert!(take_frames(&mut bytes).is_err());
        }
    }

    #[test]
    fn accepts_exact_limit_and_rejects_larger_payload() -> Result<(), String> {
        let payload = Value::String("x".repeat(IPC_LIMIT - 2));
        let mut bytes = encode_frame(1, &payload)?;
        assert_eq!(bytes.len(), IPC_LIMIT + 8);
        assert_eq!(take_frames(&mut bytes)?, vec![(1, payload)]);
        assert!(bytes.is_empty());
        assert!(encode_frame(1, &Value::String("x".repeat(IPC_LIMIT - 1))).is_err());
        Ok(())
    }

    #[test]
    fn executable_comparison_preserves_full_path_and_case_insensitivity() {
        assert_eq!(
            path_key(Path::new(r"C:\Users\Björk\Auralys\AURALYS.EXE")),
            path_key(Path::new("c:/users/BJÖRK/auralys/auralys.exe"))
        );
        assert_ne!(
            path_key(Path::new(r"C:\other\Discord.exe")),
            path_key(Path::new(r"C:\DiscordPhoenix\app\Discord.exe"))
        );
    }

    #[test]
    fn discord_matcher_accepts_installed_clients_case_insensitively() {
        let phoenix = Path::new(r"C:\Users\Björk\AppData\Local\DiscordPhoenix\app\Discord.exe");
        for path in [
            r"C:\Users\Björk\AppData\Local\DiscordPhoenix\app\Discord.exe",
            "c:/users/BJÖRK/appdata/local/DISCORDPHOENIX/APP/DISCORD.EXE",
            r"C:\Users\Björk\AppData\Local\Discord\app-1.0.9215\Discord.exe",
            r"C:\Users\Björk\AppData\Local\DiscordCanary\app-1.0.999\DiscordCanary.exe",
            r"C:\Users\Björk\AppData\Local\DiscordPTB\app-1.0.999\DiscordPTB.exe",
        ] {
            assert!(discord_path_matches(Path::new(path), phoenix), "{path}");
        }
    }

    #[test]
    fn discord_matcher_rejects_unrelated_paths_names_and_layouts() {
        let phoenix = Path::new(r"C:\Local\DiscordPhoenix\app\Discord.exe");
        for path in [
            r"C:\Other\Discord.exe",
            r"C:\Other\Discord\app-1.0\Discord.exe",
            r"C:\LocalElsewhere\Discord\app-1.0\Discord.exe",
            r"C:\Local\Discord\Discord.exe",
            r"C:\Local\Discord\app\Discord.exe",
            r"C:\Local\Discord\app-\Discord.exe",
            r"C:\Local\Discord\app-1.0\nested\Discord.exe",
            r"C:\Local\Discord\app-1.0\DiscordCanary.exe",
            r"C:\Local\DiscordCanary\app-1.0\Discord.exe",
            r"C:\Local\DiscordPhoenix\app-1.0\Discord.exe",
            r"C:\Local\Other\app-1.0\Discord.exe",
            r"Discord\app-1.0\Discord.exe",
        ] {
            assert!(!discord_path_matches(Path::new(path), phoenix), "{path}");
        }
    }

    #[test]
    fn discord_matcher_rejects_parent_directory_escape() {
        let phoenix = Path::new(r"C:\Local\DiscordPhoenix\app\Discord.exe");
        for path in [
            r"C:\Local\Discord\app-1.0\..\app-1.0\Discord.exe",
            r"C:\Local\Discord\app-1.0\..\..\..\Other\Discord.exe",
            r"C:\Local\DiscordPhoenix\app\..\app\Discord.exe",
        ] {
            assert!(!discord_path_matches(Path::new(path), phoenix), "{path}");
        }
        assert!(!discord_path_matches(
            phoenix,
            Path::new(r"C:\Local\Elsewhere\..\DiscordPhoenix\app\Discord.exe")
        ));
    }
}
