use std::{
    alloc::{Layout, alloc, alloc_zeroed, dealloc, realloc},
    ffi::c_void,
};

/// Routes the C heap of the tree-sitter runtime through the Rust global
/// allocator, so the `PeakAllocator` counts it like every other subject's.
///
/// Each block carries its size in a header in front of the returned pointer,
/// because C `free` does not pass the size back.
pub struct CHeap;

impl CHeap {
    const HEADER: usize = 16;

    /// Install the routing before any tree-sitter object exists.
    pub fn install() {
        // SAFETY: called once at start-up, before any tree-sitter allocation
        // and before any other thread exists.
        unsafe {
            tree_sitter::set_allocator(Some(tree_sitter::Allocator {
                malloc: Self::malloc,
                calloc: Self::calloc,
                realloc: Self::realloc,
                free: Self::free,
            }));
        }
    }

    fn layout(size: usize) -> Layout {
        Layout::from_size_align(size + Self::HEADER, Self::HEADER).expect("C heap layout")
    }

    /// # Safety
    /// `block` came from `alloc` with `Self::layout(size)` or is null.
    unsafe fn finish(block: *mut u8, size: usize) -> *mut c_void {
        if block.is_null() {
            return block.cast();
        }
        // SAFETY: the block has room for the header, aligned to 16.
        unsafe {
            block.cast::<usize>().write(size);
            block.add(Self::HEADER).cast()
        }
    }

    /// # Safety
    /// `pointer` was returned by `finish` and is non-null.
    unsafe fn header(pointer: *mut c_void) -> (*mut u8, usize) {
        // SAFETY: the header sits `HEADER` bytes in front of the pointer.
        unsafe {
            let block = pointer.cast::<u8>().sub(Self::HEADER);
            (block, block.cast::<usize>().read())
        }
    }

    unsafe extern "C" fn malloc(size: usize) -> *mut c_void {
        // SAFETY: the layout is never zero-sized.
        unsafe { Self::finish(alloc(Self::layout(size)), size) }
    }

    unsafe extern "C" fn calloc(count: usize, size: usize) -> *mut c_void {
        let size = count.checked_mul(size).expect("calloc size");
        // SAFETY: the layout is never zero-sized.
        unsafe { Self::finish(alloc_zeroed(Self::layout(size)), size) }
    }

    unsafe extern "C" fn realloc(pointer: *mut c_void, size: usize) -> *mut c_void {
        if pointer.is_null() {
            // SAFETY: a null realloc is a malloc.
            return unsafe { Self::malloc(size) };
        }
        // SAFETY: tree-sitter passes back a pointer from this allocator.
        unsafe {
            let (block, old) = Self::header(pointer);
            Self::finish(realloc(block, Self::layout(old), size + Self::HEADER), size)
        }
    }

    unsafe extern "C" fn free(pointer: *mut c_void) {
        if pointer.is_null() {
            return;
        }
        // SAFETY: tree-sitter passes back a pointer from this allocator.
        unsafe {
            let (block, size) = Self::header(pointer);
            dealloc(block, Self::layout(size));
        }
    }
}
