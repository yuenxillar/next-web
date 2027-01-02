//! Large-data streaming benchmark (ignored by default).
//!
//! Run with:
//! `cargo test -p next-web-excel-document --release --test large_file -- --ignored --nocapture`

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use calamine::{Reader as CalamineReader, Xlsx};
use excel_document::{
    AnalysisContext, ExcelDocument, ExcelDocumentFactory, ExcelError, ExcelReaderBuilder, ExcelRow,
    ExcelRowMap, ReadListener, WriteSheet,
};

struct CountingAlloc;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);

fn record_alloc(size: usize) {
    ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
    let current = CURRENT.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(current, Ordering::Relaxed);
}

fn record_free(size: usize) {
    CURRENT.fetch_sub(size, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        record_free(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            if new_size >= layout.size() {
                record_alloc(new_size - layout.size());
            } else {
                record_free(layout.size() - new_size);
            }
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOCATOR: CountingAlloc = CountingAlloc;

fn reset_peak() -> usize {
    let current = CURRENT.load(Ordering::Relaxed);
    PEAK.store(current, Ordering::Relaxed);
    current
}

fn peak_delta(base: usize) -> usize {
    PEAK.load(Ordering::Relaxed).saturating_sub(base)
}

#[derive(Debug, Clone, ExcelRow)]
struct BigRow {
    #[excel_property("id")]
    id: i64,
    #[excel_property("name")]
    name: String,
    #[excel_property("amount")]
    amount: f64,
}

#[derive(Default)]
struct Counter {
    count: u64,
    sum: i64,
    last_id: i64,
}

struct CountingListener(Arc<Mutex<Counter>>);

impl ReadListener<BigRow> for CountingListener {
    fn invoke(&mut self, data: &BigRow, _context: &mut AnalysisContext) -> Result<(), ExcelError> {
        let mut counter = self.0.lock().unwrap();
        counter.count += 1;
        counter.sum += data.id;
        counter.last_id = data.id;
        Ok(())
    }
}

struct MapListener(Arc<Mutex<Counter>>);

impl ReadListener<ExcelRowMap> for MapListener {
    fn invoke(
        &mut self,
        data: &ExcelRowMap,
        _context: &mut AnalysisContext,
    ) -> Result<(), ExcelError> {
        let id = data.value::<i64>("id")?.unwrap_or_default();
        let mut counter = self.0.lock().unwrap();
        counter.count += 1;
        counter.sum += id;
        counter.last_id = id;
        Ok(())
    }
}

#[test]
#[ignore = "large benchmark: run with --release --ignored --nocapture"]
fn streaming_million_rows_memory_and_speed() {
    const TOTAL: i64 = 1_000_000;
    const BATCH: i64 = 20_000;

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("excel-document-tests");
    std::fs::create_dir_all(&dir).unwrap();
    let path: PathBuf = dir.join(format!("million_{}.xlsx", std::process::id()));
    let _ = std::fs::remove_file(&path);

    // ---- streaming write, generated in batches so the source data is not held in memory ----
    let write_base = reset_peak();
    let write_start = Instant::now();
    let mut writer = ExcelDocument::write_with_path(&path)
        .unwrap()
        .streaming(true)
        .build()
        .unwrap();
    let mut id = 0i64;
    while id < TOTAL {
        let end = (id + BATCH).min(TOTAL);
        let batch: Vec<BigRow> = (id..end)
            .map(|i| BigRow {
                id: i,
                name: format!("用户{i}"),
                amount: i as f64 * 0.5,
            })
            .collect();
        writer.write_data_owned(batch, WriteSheet::default()).unwrap();
        id = end;
    }
    writer.finish().unwrap();
    let write_elapsed = write_start.elapsed();
    let write_peak = peak_delta(write_base);
    let file_size = std::fs::metadata(&path).unwrap().len();

    // ---- streaming read (struct mapping) vs dynamic `ExcelRowMap` read ----
    // Alternate the two variants over several rounds to average out cache / scheduling noise and
    // record allocator call counts so the per-row allocation pressure can be compared.
    const ROUNDS: usize = 5;
    let mut read_times: Vec<std::time::Duration> = Vec::with_capacity(ROUNDS);
    let mut map_times: Vec<std::time::Duration> = Vec::with_capacity(ROUNDS);
    let mut read_allocs = 0usize;
    let mut map_allocs = 0usize;
    let mut read_peak = 0usize;
    let mut map_peak = 0usize;

    for round in 0..ROUNDS {
        if round % 2 == 0 {
            let (elapsed, peak, allocs) = read_as_struct(&path);
            read_times.push(elapsed);
            read_peak = read_peak.max(peak);
            read_allocs = allocs;

            let (elapsed, peak, allocs) = read_as_rowmap(&path);
            map_times.push(elapsed);
            map_peak = map_peak.max(peak);
            map_allocs = allocs;
        } else {
            let (elapsed, peak, allocs) = read_as_rowmap(&path);
            map_times.push(elapsed);
            map_peak = map_peak.max(peak);
            map_allocs = allocs;

            let (elapsed, peak, allocs) = read_as_struct(&path);
            read_times.push(elapsed);
            read_peak = read_peak.max(peak);
            read_allocs = allocs;
        }
    }

    // ---- traditional full-load read with calamine for comparison ----
    let calamine_base = reset_peak();
    let calamine_start = Instant::now();
    let mut book = Xlsx::new(File::open(&path).unwrap()).unwrap();
    let range = book.worksheet_range("Sheet1").unwrap();
    let calamine_elapsed = calamine_start.elapsed();
    let calamine_peak = peak_delta(calamine_base);
    let calamine_cells = range.get_size();
    drop(range);
    drop(book);

    println!(
        "[1M rows x 3 cols] file = {:.1} MB",
        file_size as f64 / (1024.0 * 1024.0)
    );
    println!(
        "streaming write: {:?} ({:.0} rows/s), peak heap delta = {:.2} MB ({} bytes)",
        write_elapsed,
        TOTAL as f64 / write_elapsed.as_secs_f64(),
        write_peak as f64 / (1024.0 * 1024.0),
        write_peak
    );
    let read_best = *read_times.iter().min().unwrap();
    let map_best = *map_times.iter().min().unwrap();
    println!(
        "struct read    : {:?} ({:.0} rows/s), peak heap delta = {:.2} MB, {:.3} alloc/row, rounds {:?}",
        read_best,
        TOTAL as f64 / read_best.as_secs_f64(),
        read_peak as f64 / (1024.0 * 1024.0),
        read_allocs as f64 / TOTAL as f64,
        read_times
    );
    println!(
        "rowmap read    : {:?} ({:.0} rows/s), peak heap delta = {:.2} MB, {:.3} alloc/row, rounds {:?}",
        map_best,
        TOTAL as f64 / map_best.as_secs_f64(),
        map_peak as f64 / (1024.0 * 1024.0),
        map_allocs as f64 / TOTAL as f64,
        map_times
    );
    println!(
        "calamine read  : {:?} ({:.0} rows/s), peak heap delta = {:.2} MB, range = {:?}",
        calamine_elapsed,
        TOTAL as f64 / calamine_elapsed.as_secs_f64(),
        calamine_peak as f64 / (1024.0 * 1024.0),
        calamine_cells
    );

    assert!(write_peak < 64 * 1024 * 1024, "streaming write used too much memory: {write_peak}");
    assert!(read_peak < 64 * 1024 * 1024, "streaming read used too much memory: {read_peak}");
    assert!(map_peak < 64 * 1024 * 1024, "rowmap read used too much memory: {map_peak}");
    assert!(calamine_peak > read_peak);

    let _ = std::fs::remove_file(&path);
}

/// Reads the file with the `BigRow` struct mapping; returns `(elapsed, peak heap delta, allocs)`.
fn read_as_struct(path: &Path) -> (std::time::Duration, usize, usize) {
    const TOTAL: i64 = 1_000_000;
    let counter = Arc::new(Mutex::new(Counter::default()));
    let mut builder = ExcelReaderBuilder::<BigRow>::new().path(path);
    builder.register_read_listener(CountingListener(counter.clone()));
    ALLOC_CALLS.store(0, Ordering::Relaxed);
    let base = reset_peak();
    let start = Instant::now();
    builder.sheet().unwrap().do_read_with_listener().unwrap();
    let elapsed = start.elapsed();
    let peak = peak_delta(base);
    let allocs = ALLOC_CALLS.load(Ordering::Relaxed);
    let counter = counter.lock().unwrap();
    assert_eq!(counter.count, TOTAL as u64);
    assert_eq!(counter.last_id, TOTAL - 1);
    assert_eq!(counter.sum, TOTAL * (TOTAL - 1) / 2);
    (elapsed, peak, allocs)
}

/// Reads the file with dynamic `ExcelRowMap` rows (no struct mapping); same tuple as
/// [`read_as_struct`].
fn read_as_rowmap(path: &Path) -> (std::time::Duration, usize, usize) {
    const TOTAL: i64 = 1_000_000;
    let counter = Arc::new(Mutex::new(Counter::default()));
    let mut builder = ExcelReaderBuilder::<ExcelRowMap>::new().path(path);
    builder.register_read_listener(MapListener(counter.clone()));
    ALLOC_CALLS.store(0, Ordering::Relaxed);
    let base = reset_peak();
    let start = Instant::now();
    builder.sheet().unwrap().do_read_with_listener().unwrap();
    let elapsed = start.elapsed();
    let peak = peak_delta(base);
    let allocs = ALLOC_CALLS.load(Ordering::Relaxed);
    let counter = counter.lock().unwrap();
    assert_eq!(counter.count, TOTAL as u64);
    assert_eq!(counter.last_id, TOTAL - 1);
    assert_eq!(counter.sum, TOTAL * (TOTAL - 1) / 2);
    (elapsed, peak, allocs)
}
