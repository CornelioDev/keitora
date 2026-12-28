// SPDX-License-Identifier: MIT OR Apache-2.0

//! The DLLs a 64-bit Windows executable imports, read from its import and
//! delay-load import tables, for T-6.1's check that the released programs
//! need nothing Windows doesn't ship (#300).

use std::path::Path;

/// The import table's index in the optional header's data directories.
const IMPORT_TABLE: usize = 1;

/// The delay-load import table's index.
const DELAY_IMPORT_TABLE: usize = 13;

/// The magic number of a 64-bit (PE32+) optional header.
const PE32_PLUS: u16 = 0x020b;

/// A PE file's bytes.
struct Image<'a>(&'a [u8]);

/// `base` plus each of `offsets`.
fn at(base: usize, offsets: &[usize]) -> usize {
    offsets.iter().fold(base, |total, &offset| {
        total.checked_add(offset).expect("an offset in the file")
    })
}

/// The start of the item `index` of a table of items of `size` bytes.
fn item(table: usize, index: usize, size: usize) -> usize {
    at(table, &[index.checked_mul(size).expect("a small table")])
}

impl Image<'_> {
    fn u16(&self, offset: usize) -> usize {
        let bytes = self.0.get(offset..at(offset, &[2])).expect("in the file");
        usize::from(u16::from_le_bytes(bytes.try_into().expect("two bytes")))
    }

    fn u32(&self, offset: usize) -> usize {
        let bytes = self.0.get(offset..at(offset, &[4])).expect("in the file");
        let value = u32::from_le_bytes(bytes.try_into().expect("four bytes"));
        usize::try_from(value).expect("a 32-bit value fits")
    }

    /// The offset of the PE signature.
    fn header(&self) -> usize {
        let header = self.u32(0x3c);
        assert_eq!(
            self.0.get(header..at(header, &[4])),
            Some(b"PE\0\0".as_slice()),
            "a PE file"
        );
        assert_eq!(
            self.u16(at(header, &[24])),
            usize::from(PE32_PLUS),
            "a 64-bit program"
        );
        header
    }

    /// The offset in the file of the relative virtual address `rva`.
    fn offset(&self, rva: usize) -> usize {
        let header = self.header();
        let sections = at(header, &[24, self.u16(at(header, &[20]))]);
        for index in 0..self.u16(at(header, &[6])) {
            let section = item(sections, index, 40);
            let start = self.u32(at(section, &[12]));
            let size = self.u32(at(section, &[16]));
            if let Some(inside) = rva.checked_sub(start).filter(|&inside| inside < size) {
                return at(self.u32(at(section, &[20])), &[inside]);
            }
        }
        panic!("no section holds the address {rva:#x}");
    }

    /// The DLL names of the data directory `directory`, whose descriptors
    /// are `size` bytes with the name's address at `name`.
    fn names(&self, directory: usize, size: usize, name: usize) -> Vec<String> {
        let table = self.u32(item(at(self.header(), &[24, 112]), directory, 8));
        if table == 0 {
            return Vec::new();
        }
        let table = self.offset(table);
        (0..)
            .map(|index| self.u32(at(item(table, index, size), &[name])))
            .take_while(|&rva| rva != 0)
            .map(|rva| {
                let text = self.0.get(self.offset(rva)..).expect("in the file");
                let end = text.iter().position(|&byte| byte == 0).expect("a NUL");
                String::from_utf8_lossy(text.get(..end).expect("in the file")).to_lowercase()
            })
            .collect()
    }
}

/// The lowercase names of the DLLs `program` imports, delay-loaded ones
/// included.
pub(crate) fn imported_dlls(program: &Path) -> Vec<String> {
    let bytes = std::fs::read(program)
        .unwrap_or_else(|error| panic!("reads {}: {error}", program.display()));
    let image = Image(&bytes);
    let mut names = image.names(IMPORT_TABLE, 20, 12);
    names.extend(image.names(DELAY_IMPORT_TABLE, 32, 4));
    names
}
