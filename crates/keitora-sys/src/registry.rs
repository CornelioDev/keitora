// SPDX-License-Identifier: MIT OR Apache-2.0

//! The registry: reading a text value of `HKEY_LOCAL_MACHINE`, which only
//! administrators can write ([`local_machine_string`]), and reading and
//! writing values of any type through an open [`Key`] of
//! `HKEY_LOCAL_MACHINE` or `HKEY_CURRENT_USER`.

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, WIN32_ERROR,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY,
    REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteTreeW, RegDeleteValueW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};

/// How many bytes [`local_machine_string`] makes room for at first.
const FIRST_CAPACITY: usize = 1024;

/// The most bytes [`local_machine_string`] reads: a path of the longest
/// length Windows allows, with its NUL.
const MAX_CAPACITY: usize = 65_536;

/// The text value `value` of the key `subkey` of `HKEY_LOCAL_MACHINE`, such
/// as `ProfileImagePath` of
/// `SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\<SID>`, from
/// `RegGetValueW` restricted to `REG_SZ`.
///
/// A `REG_EXPAND_SZ` value is expanded, with the calling process's
/// environment (`%SystemDrive%` and the like), and read as `REG_SZ`; a value
/// of any other type is an error. The text ends at its first NUL.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `subkey` or `value` has a NUL; the
/// Win32 error otherwise, such as `ERROR_FILE_NOT_FOUND` (2) when the key
/// or the value doesn't exist, or `ERROR_UNSUPPORTED_TYPE` when the value
/// isn't text; an error if it is longer than 64 KiB.
pub fn local_machine_string(subkey: &str, value: &str) -> io::Result<OsString> {
    let subkey = to_wide(OsStr::new(subkey))?;
    let value = to_wide(OsStr::new(value))?;
    let mut capacity = FIRST_CAPACITY;
    loop {
        // `u16` items give the buffer the alignment of UTF-16 text.
        let mut buffer = vec![0_u16; capacity.div_ceil(2)];
        let mut size = u32::try_from(size_of_val(buffer.as_slice()))
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        // SAFETY: `subkey` and `value` are NUL-terminated UTF-16 strings that
        // live past the call; `buffer` is writable for `size` bytes and
        // lives past it; `size` is a valid in/out place for the length; the
        // type out parameter is optional and passed as null.
        let error = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                buffer.as_mut_ptr().cast::<c_void>(),
                &raw mut size,
            )
        };
        if error == ERROR_SUCCESS {
            let units = usize::try_from(size)
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?
                .checked_div(2)
                .unwrap_or(0);
            let text = buffer
                .get(..units)
                .ok_or_else(|| io::Error::other("the value overran its buffer"))?;
            let end = text.iter().position(|&unit| unit == 0).unwrap_or(units);
            let text = text.get(..end).unwrap_or_default();
            return Ok(OsString::from_wide(text));
        }
        // Too small: `size` is then the size needed, in bytes.
        let needed = usize::try_from(size).unwrap_or(usize::MAX);
        if error != ERROR_MORE_DATA || needed > MAX_CAPACITY || needed <= capacity {
            return Err(io::Error::from_raw_os_error(
                i32::try_from(error).unwrap_or(i32::MAX),
            ));
        }
        capacity = needed;
    }
}

/// A root key that a [`Key`] is opened under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    /// `HKEY_LOCAL_MACHINE`, which only administrators and `SYSTEM` can
    /// write.
    LocalMachine,
    /// `HKEY_CURRENT_USER`, the calling thread's user's own keys (under
    /// `SYSTEM`, the `.DEFAULT` profile's).
    CurrentUser,
}

impl Hive {
    /// The predefined handle of the hive, which is never closed.
    fn handle(self) -> HKEY {
        match self {
            Self::LocalMachine => HKEY_LOCAL_MACHINE,
            Self::CurrentUser => HKEY_CURRENT_USER,
        }
    }
}

/// What a [`Key`] is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Reading its values and their names (`KEY_QUERY_VALUE`).
    Read,
    /// Reading, setting and deleting its values (`KEY_QUERY_VALUE` and
    /// `KEY_SET_VALUE`).
    ReadWrite,
}

impl Access {
    /// The access rights to ask for, always in the 64-bit view of the
    /// registry, whatever the process's own.
    fn rights(self) -> REG_SAM_FLAGS {
        match self {
            Self::Read => KEY_QUERY_VALUE | KEY_WOW64_64KEY,
            Self::ReadWrite => KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_WOW64_64KEY,
        }
    }
}

/// A registry value: its type, such as `REG_DWORD` (4) or `REG_SZ` (1), and
/// its data, byte for byte as the registry keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    /// The value's type (`REG_*`).
    pub kind: u32,
    /// The value's data, byte for byte: a `REG_EXPAND_SZ` isn't expanded.
    /// The one change [`Key::query`] may bring is Windows': a string stored
    /// without its NUL (`REG_SZ`, `REG_EXPAND_SZ` or `REG_MULTI_SZ`) may be
    /// read with one added.
    pub data: Vec<u8>,
}

/// The type of a `REG_DWORD` value.
pub const REG_DWORD: u32 = windows_sys::Win32::System::Registry::REG_DWORD;

/// The type of a `REG_SZ` value.
pub const REG_SZ: u32 = windows_sys::Win32::System::Registry::REG_SZ;

/// The type of a `REG_BINARY` value.
pub const REG_BINARY: u32 = windows_sys::Win32::System::Registry::REG_BINARY;

/// The longest value name the registry allows, in UTF-16 units, plus its
/// NUL.
const MAX_VALUE_NAME: usize = 16_384;

/// How many times [`Key::query`] reads a value again that grew between its
/// size and its data being read.
const QUERY_ATTEMPTS: usize = 4;

/// An open registry key, closed when dropped.
#[derive(Debug)]
pub struct Key {
    /// The key's handle, never null and never a predefined one.
    raw: HKEY,
}

impl Key {
    /// Opens the key `subkey` of `hive` for `access`, with
    /// `RegOpenKeyExW`; `None` if it doesn't exist.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `subkey` has a NUL; the Win32
    /// error otherwise, such as `ERROR_ACCESS_DENIED` (5).
    pub fn open(hive: Hive, subkey: &str, access: Access) -> io::Result<Option<Self>> {
        let subkey = to_wide(OsStr::new(subkey))?;
        let mut raw: HKEY = ptr::null_mut();
        // SAFETY: the hive's handle is a predefined key; `subkey` is a
        // NUL-terminated UTF-16 string that lives past the call; `raw` is a
        // valid place for the new handle, which is owned by the returned
        // `Key` from here on.
        let error = unsafe {
            RegOpenKeyExW(
                hive.handle(),
                subkey.as_ptr(),
                0,
                access.rights(),
                &raw mut raw,
            )
        };
        match error {
            ERROR_SUCCESS => Self::from_raw(raw).map(Some),
            ERROR_FILE_NOT_FOUND => Ok(None),
            error => Err(win32_error(error)),
        }
    }

    /// Opens the key `subkey` of `hive` for `access`, creating it and the
    /// keys above it that don't exist, with `RegCreateKeyExW`. A key it
    /// creates is persistent and gets the security its parent passes on.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `subkey` has a NUL; the Win32
    /// error otherwise, such as `ERROR_ACCESS_DENIED` (5).
    pub fn create(hive: Hive, subkey: &str, access: Access) -> io::Result<Self> {
        let subkey = to_wide(OsStr::new(subkey))?;
        let mut raw: HKEY = ptr::null_mut();
        // SAFETY: the hive's handle is a predefined key; `subkey` is a
        // NUL-terminated UTF-16 string that lives past the call; the class,
        // the security attributes and the disposition are optional and
        // passed as null; `raw` is a valid place for the new handle, which
        // is owned by the returned `Key` from here on.
        let error = unsafe {
            RegCreateKeyExW(
                hive.handle(),
                subkey.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                access.rights(),
                ptr::null(),
                &raw mut raw,
                ptr::null_mut(),
            )
        };
        if error != ERROR_SUCCESS {
            return Err(win32_error(error));
        }
        Self::from_raw(raw)
    }

    /// Takes ownership of `raw`, a key handle that the caller owns alone.
    fn from_raw(raw: HKEY) -> io::Result<Self> {
        if raw.is_null() {
            return Err(io::Error::other("the registry returned no key"));
        }
        Ok(Self { raw })
    }

    /// The value `name` of the key, of any type, with `RegQueryValueExW`;
    /// `None` if it doesn't exist. An empty name is the key's default value.
    /// `RegQueryValueExW` may add a NUL to a string stored without one.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `name` has a NUL; the Win32 error
    /// otherwise; an error if the value keeps growing while it is read.
    pub fn query(&self, name: &str) -> io::Result<Option<Value>> {
        let name = to_wide(OsStr::new(name))?;
        let mut capacity = 0_usize;
        for _ in 0..QUERY_ATTEMPTS {
            let mut data = vec![0_u8; capacity];
            let mut kind = 0_u32;
            let mut size =
                u32::try_from(capacity).map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
            let buffer = if capacity == 0 {
                ptr::null_mut()
            } else {
                data.as_mut_ptr()
            };
            // SAFETY: `self.raw` is an open key; `name` is a NUL-terminated
            // UTF-16 string that lives past the call; `buffer` is null or
            // writable for `size` bytes and lives past the call; `kind` and
            // `size` are valid places for the type and the length.
            let error = unsafe {
                RegQueryValueExW(
                    self.raw,
                    name.as_ptr(),
                    ptr::null(),
                    &raw mut kind,
                    buffer,
                    &raw mut size,
                )
            };
            let needed = usize::try_from(size).unwrap_or(usize::MAX);
            match error {
                ERROR_SUCCESS if needed <= capacity => {
                    data.truncate(needed);
                    return Ok(Some(Value { kind, data }));
                }
                // Asked with no buffer, or too small: `size` is the size
                // needed, in bytes.
                ERROR_SUCCESS | ERROR_MORE_DATA => capacity = needed,
                ERROR_FILE_NOT_FOUND => return Ok(None),
                error => return Err(win32_error(error)),
            }
        }
        Err(io::Error::other(
            "the value kept changing while it was read",
        ))
    }

    /// Sets the value `name` of the key to `value`, of its type and with its
    /// data unchanged, with `RegSetValueExW`. An empty name is the key's
    /// default value.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `name` has a NUL; the Win32 error
    /// otherwise, such as `ERROR_ACCESS_DENIED` (5) for a key opened only
    /// for [`Access::Read`].
    pub fn set(&self, name: &str, value: &Value) -> io::Result<()> {
        let name = to_wide(OsStr::new(name))?;
        let size = u32::try_from(value.data.len())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let data = if value.data.is_empty() {
            ptr::null()
        } else {
            value.data.as_ptr()
        };
        // SAFETY: `self.raw` is an open key; `name` is a NUL-terminated
        // UTF-16 string that lives past the call; `data` is null for no
        // data, or readable for `size` bytes and lives past the call.
        let error = unsafe { RegSetValueExW(self.raw, name.as_ptr(), 0, value.kind, data, size) };
        if error != ERROR_SUCCESS {
            return Err(win32_error(error));
        }
        Ok(())
    }

    /// Deletes the value `name` of the key, with `RegDeleteValueW`. Returns
    /// whether it existed: deleting a missing value changes nothing.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `name` has a NUL; the Win32 error
    /// otherwise, such as `ERROR_ACCESS_DENIED` (5).
    pub fn delete_value(&self, name: &str) -> io::Result<bool> {
        let name = to_wide(OsStr::new(name))?;
        // SAFETY: `self.raw` is an open key; `name` is a NUL-terminated
        // UTF-16 string that lives past the call.
        let error = unsafe { RegDeleteValueW(self.raw, name.as_ptr()) };
        match error {
            ERROR_SUCCESS => Ok(true),
            ERROR_FILE_NOT_FOUND => Ok(false),
            error => Err(win32_error(error)),
        }
    }

    /// The names of the key's values, in the registry's order, with
    /// `RegEnumValueW`. The default value, if set, has an empty name.
    ///
    /// # Errors
    ///
    /// The Win32 error of a call that failed; an error if the values change
    /// while they are listed, which can make the list skip or repeat one.
    pub fn value_names(&self) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        let mut buffer = vec![0_u16; MAX_VALUE_NAME];
        for index in 0..=u32::MAX {
            let mut length = u32::try_from(buffer.len())
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
            // SAFETY: `self.raw` is an open key; `buffer` is writable for
            // `length` UTF-16 units and lives past the call; `length` is a
            // valid in/out place for its length; the type, the data and its
            // size are optional and passed as null.
            let error = unsafe {
                RegEnumValueW(
                    self.raw,
                    index,
                    buffer.as_mut_ptr(),
                    &raw mut length,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            match error {
                ERROR_SUCCESS => {
                    let length = usize::try_from(length).unwrap_or(usize::MAX);
                    let name = buffer
                        .get(..length)
                        .ok_or_else(|| io::Error::other("a value name overran its buffer"))?;
                    names.push(OsString::from_wide(name));
                }
                ERROR_NO_MORE_ITEMS => return Ok(names),
                error => return Err(win32_error(error)),
            }
        }
        Err(io::Error::other("the key has too many values to list"))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: `raw` is an open key that this `Key` owns alone, closed
        // once, here.
        let _ = unsafe { RegCloseKey(self.raw) };
    }
}

/// Deletes the key `subkey` of `hive` with every key and value below it, with
/// `RegDeleteTreeW`, in the calling process's view of the registry (the
/// 64-bit one, as Keitora is only built for x64). Returns whether it existed:
/// deleting a missing key changes nothing. A failure can leave part of the
/// tree deleted.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `subkey` is empty, which would mean the
/// whole hive, or has a NUL; the Win32 error otherwise, such as
/// `ERROR_ACCESS_DENIED` (5).
pub fn delete_tree(hive: Hive, subkey: &str) -> io::Result<bool> {
    if subkey.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "deleting a whole hive isn't allowed",
        ));
    }
    let subkey = to_wide(OsStr::new(subkey))?;
    // SAFETY: the hive's handle is a predefined key; `subkey` is a
    // NUL-terminated UTF-16 string that lives past the call.
    let error = unsafe { RegDeleteTreeW(hive.handle(), subkey.as_ptr()) };
    match error {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        error => Err(win32_error(error)),
    }
}

/// The Win32 error `error` as an [`io::Error`].
fn win32_error(error: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(i32::try_from(error).unwrap_or(i32::MAX))
}

/// `text` as a NUL-terminated UTF-16 string.
fn to_wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a registry name can't contain NUL",
        ));
    }
    wide.push(0);
    Ok(wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key of Windows's own version, present on every installation.
    const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    #[test]
    fn reads_a_text_value() {
        let root = local_machine_string(CURRENT_VERSION, "SystemRoot").expect("reads");
        let text = root.to_string_lossy();
        assert_eq!(text.get(1..3), Some(r":\"), "{text}");
    }

    #[test]
    fn expands_an_expandable_value() {
        // `ProgramData` of `ProfileList` is `%SystemDrive%\ProgramData`.
        let data = local_machine_string(&format!(r"{CURRENT_VERSION}\ProfileList"), "ProgramData")
            .expect("reads");
        let text = data.to_string_lossy();
        assert!(!text.contains('%'), "{text}");
        assert_eq!(text.get(1..3), Some(r":\"), "{text}");
    }

    #[test]
    fn a_missing_value_or_key_is_not_found() {
        for (key, value) in [
            (CURRENT_VERSION, "ZqNoSuchValue7731"),
            (r"SOFTWARE\ZqNoSuchKey7731", "Value"),
        ] {
            let error = local_machine_string(key, value).expect_err("missing");
            assert_eq!(error.raw_os_error(), Some(2), "{key} {value}: {error}");
        }
    }

    #[test]
    fn a_value_that_isnt_text_is_an_error() {
        // `InstallDate` is a `REG_DWORD`.
        assert!(local_machine_string(CURRENT_VERSION, "InstallDate").is_err());
    }

    #[test]
    fn a_nul_is_refused() {
        let error = local_machine_string("a\0b", "c").expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let error = local_machine_string(CURRENT_VERSION, "c\0").expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    /// A key of this test's own under `HKEY_CURRENT_USER\Software`, deleted
    /// with `reg.exe` when dropped.
    struct TestKey(String);

    impl TestKey {
        fn new(test: &str) -> Self {
            let key = Self(format!(
                r"Software\Keitora-test-sys-registry-{}-{test}",
                std::process::id()
            ));
            key.delete();
            key
        }

        fn delete(&self) {
            let reg = std::path::PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"))
                .join(r"System32\reg.exe");
            let _ = std::process::Command::new(reg)
                .args(["delete", &format!(r"HKEY_CURRENT_USER\{}", self.0), "/f"])
                .output();
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            self.delete();
        }
    }

    fn dword(value: u32) -> Value {
        Value {
            kind: REG_DWORD,
            data: value.to_le_bytes().to_vec(),
        }
    }

    #[test]
    fn a_tree_is_deleted_whole_but_never_a_hive() {
        let test = TestKey::new("tree");
        let nested = format!(r"{}\Nested\Deeper", test.0);
        Key::create(Hive::CurrentUser, &nested, Access::ReadWrite)
            .expect("creates")
            .set("Number", &dword(7))
            .expect("sets");
        assert!(delete_tree(Hive::CurrentUser, &test.0).expect("deletes"));
        assert!(
            Key::open(Hive::CurrentUser, &test.0, Access::Read)
                .expect("opens")
                .is_none()
        );
        assert!(
            !delete_tree(Hive::CurrentUser, &test.0).expect("nothing to delete"),
            "it was already gone"
        );
        let error = delete_tree(Hive::CurrentUser, "").expect_err("the whole hive");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_missing_key_opens_as_none() {
        let key = TestKey::new("missing");
        assert!(
            Key::open(Hive::CurrentUser, &key.0, Access::Read)
                .expect("opens")
                .is_none()
        );
    }

    #[test]
    fn values_of_any_type_are_set_read_listed_and_deleted() {
        let test = TestKey::new("values");
        let path = format!(r"{}\Nested\Deeper", test.0);
        let key = Key::create(Hive::CurrentUser, &path, Access::ReadWrite).expect("creates");
        assert_eq!(key.query("Missing").expect("queries"), None);
        assert!(key.value_names().expect("lists").is_empty());

        let binary = Value {
            kind: REG_BINARY,
            data: vec![1, 2, 3],
        };
        // A string stored without its NUL, which Windows may add when it
        // is read.
        let text = Value {
            kind: REG_SZ,
            data: vec![b'h', 0, b'i', 0],
        };
        let empty = Value {
            kind: REG_BINARY,
            data: Vec::new(),
        };
        let large = Value {
            kind: REG_BINARY,
            data: vec![7; 5000],
        };
        key.set("Number", &dword(7)).expect("sets");
        key.set("Bytes", &binary).expect("sets");
        key.set("Text", &text).expect("sets");
        key.set("Empty", &empty).expect("sets");
        key.set("Large", &large).expect("sets");

        let reopened = Key::open(Hive::CurrentUser, &path, Access::Read)
            .expect("opens")
            .expect("exists");
        assert_eq!(reopened.query("Number").expect("reads"), Some(dword(7)));
        assert_eq!(reopened.query("Bytes").expect("reads"), Some(binary));
        let read = reopened.query("Text").expect("reads").expect("exists");
        assert_eq!(read.kind, REG_SZ);
        assert!(
            read.data == text.data || read.data == [b'h', 0, b'i', 0, 0, 0],
            "{read:?}"
        );
        assert_eq!(reopened.query("Empty").expect("reads"), Some(empty));
        assert_eq!(reopened.query("Large").expect("reads"), Some(large));
        let mut names = reopened.value_names().expect("lists");
        names.sort();
        assert_eq!(names, ["Bytes", "Empty", "Large", "Number", "Text"]);

        assert!(
            reopened.set("Number", &dword(8)).is_err(),
            "a key opened for reading can't be written"
        );
        assert!(key.delete_value("Number").expect("deletes"), "it existed");
        assert!(
            !key.delete_value("Number").expect("deletes"),
            "already gone"
        );
        assert_eq!(key.query("Number").expect("queries"), None);
    }

    #[test]
    fn a_nul_in_a_key_name_is_refused() {
        let error = Key::open(Hive::CurrentUser, "a\0b", Access::Read).expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let error = Key::create(Hive::CurrentUser, "a\0b", Access::Read).expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn the_local_machine_is_readable() {
        let key = Key::open(Hive::LocalMachine, CURRENT_VERSION, Access::Read)
            .expect("opens")
            .expect("exists");
        let install_date = key.query("InstallDate").expect("reads").expect("exists");
        assert_eq!(install_date.kind, REG_DWORD);
        assert_eq!(install_date.data.len(), 4);
    }
}
