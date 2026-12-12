//! A read-only COM stream over a byte range of a file, so Media Foundation can play a video
//! that is embedded in a project file without extracting it first.

use std::ffi::c_void;
use std::fs::File;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, S_FALSE, S_OK, STG_E_ACCESSDENIED, STG_E_INVALIDFUNCTION, STG_E_INVALIDPOINTER};
use windows::Win32::Media::MediaFoundation::{IMFAttributes, IMFByteStream, MF_BYTESTREAM_ORIGIN_NAME, MFCreateMFByteStreamOnStream};
use windows::Win32::System::Com::*;
use windows::core::{HRESULT, HSTRING, Interface, Result, implement};

/// Readers share the file for writing and deleting too, so the project can be re-saved (header
/// rewritten in place, or replaced by a new file) while its videos are playing.
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;

pub fn open_shared(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new().read(true).share_mode(SHARE_ALL).open(path)
}

#[implement(IStream)]
struct RegionStream {
    file: Arc<File>,
    offset: u64,
    len: u64,
    pos: Mutex<u64>,
}

impl RegionStream {
    fn pos(&self) -> std::sync::MutexGuard<'_, u64> {
        self.pos.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl ISequentialStream_Impl for RegionStream_Impl {
    fn Read(&self, pv: *mut c_void, cb: u32, pcbread: *mut u32) -> HRESULT {
        if pv.is_null() {
            return STG_E_INVALIDPOINTER;
        }
        let mut pos = self.pos();
        let want = (cb as u64).min(self.len.saturating_sub(*pos)) as usize;
        let buf = unsafe { std::slice::from_raw_parts_mut(pv as *mut u8, want) };
        let mut done = 0;
        while done < want {
            match self.file.seek_read(&mut buf[done..], self.offset + *pos + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return e.raw_os_error().map_or(E_FAIL, |c| HRESULT::from_win32(c as u32)),
            }
        }
        *pos += done as u64;
        if !pcbread.is_null() {
            unsafe { *pcbread = done as u32 };
        }
        if done < cb as usize { S_FALSE } else { S_OK }
    }

    fn Write(&self, _pv: *const c_void, _cb: u32, _pcbwritten: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for RegionStream_Impl {
    fn Seek(&self, dlibmove: i64, dworigin: STREAM_SEEK, plibnewposition: *mut u64) -> Result<()> {
        let mut pos = self.pos();
        let base = match dworigin {
            STREAM_SEEK_SET => 0i128,
            STREAM_SEEK_CUR => *pos as i128,
            STREAM_SEEK_END => self.len as i128,
            _ => return Err(STG_E_INVALIDFUNCTION.into()),
        };
        let new = base + dlibmove as i128;
        if new < 0 {
            return Err(STG_E_INVALIDFUNCTION.into());
        }
        *pos = new as u64;
        if !plibnewposition.is_null() {
            unsafe { *plibnewposition = *pos };
        }
        Ok(())
    }

    fn SetSize(&self, _libnewsize: u64) -> Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }

    fn CopyTo(&self, _pstm: windows::core::Ref<IStream>, _cb: u64, _pcbread: *mut u64, _pcbwritten: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _grfcommitflags: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn LockRegion(&self, _liboffset: u64, _cb: u64, _dwlocktype: &LOCKTYPE) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn UnlockRegion(&self, _liboffset: u64, _cb: u64, _dwlocktype: u32) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn Stat(&self, pstatstg: *mut STATSTG, _grfstatflag: &STATFLAG) -> Result<()> {
        if pstatstg.is_null() {
            return Err(STG_E_INVALIDPOINTER.into());
        }
        unsafe {
            *pstatstg = STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: self.len, grfMode: STGM_READ, ..Default::default() };
        }
        Ok(())
    }

    fn Clone(&self) -> Result<IStream> {
        let pos = *self.pos();
        Ok(RegionStream { file: self.file.clone(), offset: self.offset, len: self.len, pos: Mutex::new(pos) }.into())
    }
}

/// A Media Foundation byte stream over `length` bytes of `path` starting at `offset`. `name`
/// (the original file name) tells Media Foundation the container format.
pub fn region_byte_stream(path: &Path, offset: u64, length: u64, name: &str) -> Result<IMFByteStream> {
    let file = open_shared(path).map_err(|e| windows::core::Error::from(HRESULT::from_win32(e.raw_os_error().unwrap_or(0) as u32)))?;
    let total = file.metadata().map(|m| m.len()).unwrap_or(0);
    if offset.checked_add(length).is_none_or(|end| end > total) {
        return Err(windows::core::Error::from(HRESULT::from_win32(0x0000_000D))); // ERROR_INVALID_DATA
    }
    let stream: IStream = RegionStream { file: Arc::new(file), offset, len: length, pos: Mutex::new(0) }.into();
    unsafe {
        let bs = MFCreateMFByteStreamOnStream(&stream)?;
        if let Ok(attrs) = bs.cast::<IMFAttributes>() {
            let _ = attrs.SetString(&MF_BYTESTREAM_ORIGIN_NAME, &HSTRING::from(name));
        }
        Ok(bs)
    }
}
