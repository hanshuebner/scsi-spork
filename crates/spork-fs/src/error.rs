//! Errors of the file system layer.

/// Why a file system operation failed; `E` is the block device's error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error<E> {
    /// The block device failed.
    Device(E),
    /// Neither the first partition nor the whole device holds a FAT or
    /// exFAT volume (PLT-055: `SD card without filesystem!`).
    NoFilesystem,
    /// A FAT or exFAT volume with logical sectors other than 512 bytes.
    UnsupportedSectorSize,
    /// On-disk structures contradict each other: a cluster number out of
    /// range, a cluster chain shorter than the file, a bad-cluster mark in
    /// a chain, a cluster loop.
    Corrupt,
    /// A path component does not exist.
    NotFound,
    /// A path component other than the last, or the target of
    /// [`crate::Volume::open_dir`], is a file.
    NotADirectory,
    /// The target of [`crate::Volume::open_file`] is a directory.
    IsADirectory,
    /// A name does not fit the caller's buffer. The directory iterator has
    /// moved past the entry, so iteration continues with the next call.
    NameTooLong,
    /// The file has more extents than the extent list holds.
    TooFragmented {
        /// Number of extents of the file.
        fragments: u32,
    },
    /// An access past the end of the file.
    OutOfRange,
    /// A write to a file with the read-only attribute.
    ReadOnly,
    /// A write past an exFAT file's valid data length, which needs a
    /// directory update.
    BeyondValidData,
    /// An entry of that name exists.
    Exists,
    /// The name is not a valid long file name.
    InvalidName,
    /// The volume has fewer free clusters than the file needs.
    NoSpace,
    /// The directory has no free entries and cannot grow: a FAT12/16 root
    /// directory, or a FAT directory at 65536 entries.
    DirectoryFull,
    /// The size exceeds the file system's limit (4 GiB - 1 on FAT).
    FileTooLarge,
    /// The volume cannot be written: an exFAT volume whose allocation
    /// bitmap or up-case table is missing or not in consecutive clusters.
    Unsupported,
}

impl<E> From<E> for Error<E> {
    fn from(e: E) -> Self {
        Error::Device(e)
    }
}
