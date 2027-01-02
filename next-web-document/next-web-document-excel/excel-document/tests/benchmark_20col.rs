//! Fesod-style benchmark: 20 columns, XLSX read/write at 10K and 100K rows.
//!
//! Mirrors `org.apache.fesod.sheet.benchmark` (`BenchmarkData` 20-column model: 9 strings,
//! 7 numeric, boolean, 2 date strings, 1 decimal-as-f64) with deterministic data
//! (fixed seed 42, date anchor 2024-01-01). Reports average ms/op, bytes allocated per op
//! (the equivalent of JMH `-prof gc` `gc.alloc.rate.norm`) and peak heap delta.
//!
//! Run with:
//! `cargo test -p next-web-excel-document --release --test benchmark_20col -- --ignored --nocapture`

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use excel_document::{
    AnalysisContext, ExcelError, ExcelRow, ReadListener, WriteSheet,
};

// ---------------------------------------------------------------------------------------------
// Counting allocator (bytes allocated and peak heap delta)
// ---------------------------------------------------------------------------------------------

struct CountingAlloc;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

fn record_alloc(size: usize) {
    ALLOC_BYTES.fetch_add(size, Ordering::Relaxed);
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

fn begin_measure() -> usize {
    ALLOC_BYTES.store(0, Ordering::Relaxed);
    let current = CURRENT.load(Ordering::Relaxed);
    PEAK.store(current, Ordering::Relaxed);
    current
}

fn end_measure(base: usize) -> (usize, usize) {
    (
        ALLOC_BYTES.load(Ordering::Relaxed),
        PEAK.load(Ordering::Relaxed).saturating_sub(base),
    )
}

// ---------------------------------------------------------------------------------------------
// 20-column row model (mirrors Fesod `BenchmarkData`)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, ExcelRow)]
#[allow(dead_code)]
struct BenchRow {
    #[excel_property("ID")]
    id: i64,
    #[excel_property("String Data")]
    string_data: String,
    #[excel_property("Integer Value")]
    int_value: i32,
    #[excel_property("Long Value")]
    long_value: i64,
    #[excel_property("Double Value")]
    double_value: f64,
    #[excel_property("BigDecimal Value")]
    big_decimal_value: f64,
    #[excel_property("Boolean Flag")]
    boolean_flag: bool,
    #[excel_property("Date Value")]
    date_value: String,
    #[excel_property("DateTime Value")]
    date_time_value: String,
    #[excel_property("Category")]
    category: String,
    #[excel_property("Description")]
    description: String,
    #[excel_property("Status")]
    status: String,
    #[excel_property("Float Value")]
    float_value: f32,
    #[excel_property("Short Value")]
    short_value: i16,
    #[excel_property("Byte Value")]
    byte_value: i8,
    #[excel_property("Extra Data 1")]
    extra_data1: String,
    #[excel_property("Extra Data 2")]
    extra_data2: String,
    #[excel_property("Extra Data 3")]
    extra_data3: String,
    #[excel_property("Extra Data 4")]
    extra_data4: String,
    #[excel_property("Extra Data 5")]
    extra_data5: String,
}

const CATEGORIES: [&str; 10] = [
    "Electronics",
    "Books",
    "Clothing",
    "Home & Garden",
    "Sports",
    "Automotive",
    "Health & Beauty",
    "Toys & Games",
    "Food & Beverage",
    "Office Supplies",
];

const STATUSES: [&str; 7] = [
    "Active",
    "Inactive",
    "Pending",
    "Processing",
    "Completed",
    "Cancelled",
    "On Hold",
];

const SAMPLE_WORDS: [&str; 32] = [
    "Lorem", "ipsum", "dolor", "sit", "amet", "consectetur", "adipiscing", "elit", "sed", "do",
    "eiusmod", "tempor", "incididunt", "ut", "labore", "et", "dolore", "magna", "aliqua", "enim",
    "ad", "minim", "veniam", "quis", "nostrud", "exercitation", "ullamco", "laboris", "nisi",
    "aliquip", "ex", "commodo",
];

/// SplitMix64, deterministic PRNG (fixed seed 42 like Fesod's `DataGenerator`).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_bounded(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn next_bool(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

fn random_string(rng: &mut Rng, min_len: usize, max_len: usize) -> String {
    let len = min_len + rng.next_bounded((max_len - min_len + 1) as u64) as usize;
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        if rng.next_bool() {
            out.push((b'a' + rng.next_bounded(26) as u8) as char);
        } else {
            out.push((b'0' + rng.next_bounded(10) as u8) as char);
        }
    }
    out
}

fn random_description(rng: &mut Rng) -> String {
    let words = 3 + rng.next_bounded(8) as usize;
    let mut out = String::new();
    for index in 0..words {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(SAMPLE_WORDS[rng.next_bounded(SAMPLE_WORDS.len() as u64) as usize]);
    }
    out
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn format_date(days_since_epoch: i64) -> String {
    let (y, m, d) = civil_from_days(days_since_epoch);
    format!("{y:04}-{m:02}-{d:02}")
}

fn format_date_time(seconds_since_2023_01_01: u64) -> String {
    let days = (seconds_since_2023_01_01 / 86_400) as i64;
    let rem = seconds_since_2023_01_01 % 86_400;
    let (y, m, d) = civil_from_days(19_723 + days); // 2024-01-01 is day 19723
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn generate_rows(rows: usize) -> Vec<BenchRow> {
    let mut rng = Rng::new(42);
    // Date anchor 2024-01-01 = 19723 days since epoch.
    const ANCHOR_DAYS: i64 = 19_723;
    const FIVE_YEARS_DAYS: i64 = 1_826; // 2024-01-01 minus 5 years (2020-01-01 is 2020 leap year)
    const ONE_YEAR_SECONDS: u64 = 365 * 86_400;
    let mut out = Vec::with_capacity(rows);
    for index in 0..rows {
        let id = index as i64 + 1;
        let day = ANCHOR_DAYS - FIVE_YEARS_DAYS + rng.next_bounded(FIVE_YEARS_DAYS as u64) as i64;
        let secs = rng.next_bounded(ONE_YEAR_SECONDS);
        out.push(BenchRow {
            id,
            string_data: random_string(&mut rng, 10, 50),
            int_value: rng.next_bounded(1_000_000) as i32,
            long_value: rng.next_u64() as i64,
            double_value: rng.next_f64() * 1_000_000.0,
            big_decimal_value: (rng.next_f64() * 1_000_000.0 * 100.0).round() / 100.0,
            boolean_flag: rng.next_bool(),
            date_value: format_date(day),
            date_time_value: format_date_time(secs),
            category: CATEGORIES[rng.next_bounded(CATEGORIES.len() as u64) as usize].to_owned(),
            description: random_description(&mut rng),
            status: STATUSES[rng.next_bounded(STATUSES.len() as u64) as usize].to_owned(),
            float_value: (rng.next_f64() * 1000.0) as f32,
            short_value: rng.next_bounded(i16::MAX as u64) as i16,
            byte_value: rng.next_bounded(i8::MAX as u64) as i8,
            extra_data1: random_string(&mut rng, 5, 20),
            extra_data2: random_string(&mut rng, 5, 20),
            extra_data3: random_string(&mut rng, 5, 20),
            extra_data4: random_string(&mut rng, 5, 20),
            extra_data5: random_string(&mut rng, 5, 20),
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Benchmark harness
// ---------------------------------------------------------------------------------------------

const WARMUP: usize = 3;

struct Stats {
    avg: Duration,
    best: Duration,
    alloc_bytes: usize,
    peak: usize,
}

fn run_rounds(mut op: impl FnMut()) -> Stats {
    for _ in 0..WARMUP {
        op();
    }
    let mut times = Vec::new();
    let mut alloc_bytes = 0usize;
    let mut peak = 0usize;
    for _ in 0..5 {
        let base = begin_measure();
        let start = Instant::now();
        op();
        let elapsed = start.elapsed();
        let (bytes, peak_delta) = end_measure(base);
        times.push(elapsed);
        alloc_bytes = alloc_bytes.max(bytes);
        peak = peak.max(peak_delta);
    }
    let total: Duration = times.iter().sum();
    Stats {
        avg: total / times.len() as u32,
        best: *times.iter().min().unwrap(),
        alloc_bytes,
        peak,
    }
}

fn temp_file(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("excel-document-tests");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}_{}.xlsx", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

struct CountingListener {
    rows: usize,
    checksum: i64,
}

impl ReadListener<BenchRow> for CountingListener {
    fn invoke(
        &mut self,
        data: &BenchRow,
        _context: &mut AnalysisContext,
    ) -> Result<(), ExcelError> {
        self.rows += 1;
        self.checksum = self
            .checksum
            .wrapping_add(black_box(data.id))
            .wrapping_add(data.string_data.len() as i64);
        Ok(())
    }
}

fn write_file(path: &Path, rows: &[BenchRow]) {
    let mut writer = excel_document::ExcelWriterBuilder::default()
        .path(path.to_path_buf())
        .streaming(true)
        .build()
        .unwrap();
    writer.write_data(rows, WriteSheet::default()).unwrap();
    writer.finish().unwrap();
}

fn benchmark_dataset(file_name: &str, rows_count: usize) {
    let rows = generate_rows(rows_count);
    let path = temp_file(file_name);

    // Pre-generate the read file once (outside measurement).
    write_file(&path, &rows);
    let file_size = std::fs::metadata(&path).unwrap().len();

    // Correctness check once (outside measurement): every row round-trips with its first value.
    let checked: Vec<BenchRow> = excel_document::ExcelReaderBuilder::<BenchRow>::new()
        .path(&path)
        .sheet()
        .unwrap()
        .do_read()
        .unwrap();
    assert_eq!(checked.len(), rows_count);
    assert_eq!(checked[0].id, 1);
    assert_eq!(checked[rows_count - 1].id, rows_count as i64);
    drop(checked);

    // ---- write: fresh writer + write_data(&rows) + finish, overwriting the same file ----
    let write_stats = run_rounds(|| {
        let mut writer = excel_document::ExcelWriterBuilder::default()
            .path(path.clone())
            .streaming(true)
            .build()
            .unwrap();
        writer.write_data(&rows, WriteSheet::default()).unwrap();
        writer.finish().unwrap();
    });

    // ---- same write with zip compression level 1 (faster, larger file) ----
    let write_fast_stats = run_rounds(|| {
        let mut writer = excel_document::ExcelWriterBuilder::default()
            .path(path.clone())
            .streaming(true)
            .compression_level(1)
            .build()
            .unwrap();
        writer.write_data(&rows, WriteSheet::default()).unwrap();
        writer.finish().unwrap();
    });
    let fast_file_size = std::fs::metadata(&path).unwrap().len();

    // ---- read: streaming reader + 20-column mapping + listener ----
    let read_stats = run_rounds(|| {
        let mut builder = excel_document::ExcelReaderBuilder::<BenchRow>::new().path(&path);
        builder.register_read_listener(CountingListener {
            rows: 0,
            checksum: 0,
        });
        builder.sheet().unwrap().do_read_with_listener().unwrap();
    });

    println!(
        "[{rows_count} rows x 20 cols] file = {:.1} MB",
        file_size as f64 / (1024.0 * 1024.0)
    );
    println!(
        "  write xlsx : avg {:>7.1} ms/op (best {:>7.1}), {:>7.0} rows/s, alloc {:>7.1} MB/op, peak heap {:>5.2} MB",
        write_stats.avg.as_secs_f64() * 1e3,
        write_stats.best.as_secs_f64() * 1e3,
        rows_count as f64 / write_stats.avg.as_secs_f64(),
        write_stats.alloc_bytes as f64 / (1024.0 * 1024.0),
        write_stats.peak as f64 / (1024.0 * 1024.0),
    );
    println!(
        "  write xlsx L1: avg {:>7.1} ms/op (best {:>7.1}), file {:.1} MB (compression_level(1))",
        write_fast_stats.avg.as_secs_f64() * 1e3,
        write_fast_stats.best.as_secs_f64() * 1e3,
        fast_file_size as f64 / (1024.0 * 1024.0),
    );
    println!(
        "  read  xlsx : avg {:>7.1} ms/op (best {:>7.1}), {:>7.0} rows/s, alloc {:>7.1} MB/op, peak heap {:>5.2} MB",
        read_stats.avg.as_secs_f64() * 1e3,
        read_stats.best.as_secs_f64() * 1e3,
        rows_count as f64 / read_stats.avg.as_secs_f64(),
        read_stats.alloc_bytes as f64 / (1024.0 * 1024.0),
        read_stats.peak as f64 / (1024.0 * 1024.0),
    );

    let _ = std::fs::remove_file(&path);
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn fesod_style_20_columns() {
    benchmark_dataset("bench20_10k", 10_000);
    benchmark_dataset("bench20_100k", 100_000);
}
