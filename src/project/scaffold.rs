use std::fs;
use std::path::Path;

pub fn create_project_scaffold(target_dir: &Path, clean: bool) -> Result<(), String> {
    let src_dir = target_dir.join("src");
    let lib_dir = target_dir.join("lib");

    fs::create_dir_all(&src_dir).map_err(|err| err.to_string())?;
    fs::create_dir_all(&lib_dir).map_err(|err| err.to_string())?;

    write_if_missing(
        &target_dir.join("zito.project"),
        "Name: MyZitoProject\nVersion: 1.0\nMain: main.zito\nArchitecture: x86_64\nBundleLibs: 0\n",
    )?;
    write_if_missing(&lib_dir.join("std.zito"), std_lib_source())?;
    write_if_missing(&lib_dir.join("sys.zito"), sys_lib_source())?;
    if clean {
        write_if_missing(&src_dir.join("main.zito"), clean_main_source())?;
    } else {
        write_if_missing(&src_dir.join("helpers.zito"), helpers_source())?;
        write_if_missing(&src_dir.join("main.zito"), main_source())?;
    }

    Ok(())
}

fn write_if_missing(path: &Path, content: &str) -> Result<(), String> {
    if !path.exists() {
        fs::write(path, content).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn std_lib_source() -> &'static str {
    r#"fn abs(any value) -> any { return __abs(value); }
fn round(any value) -> int { return __round(value); }
fn floor(any value) -> int { return __floor(value); }
fn ceil(any value) -> int { return __ceil(value); }
fn sqrt(any value) -> float { return __sqrt(value); }
fn pow(any base, any exponent) -> float { return __pow(base, exponent); }
fn min(any a, any b) -> any { return __min(a, b); }
fn max(any a, any b) -> any { return __max(a, b); }
fn clamp(any value, any min_value, any max_value) -> any { return __clamp(value, min_value, max_value); }
fn random(longint min, longint max) -> longint { return __random(min, max); }
fn seed_random(longint seed) { __seed_random(seed); }
fn float_bits(float value) -> longint { return __float_bits(value); }
fn bits_float(longint bits) -> float { return __bits_float(bits); }

fn get_env(string name) -> string { return __get_env(name); }
fn get_os() -> string { return __get_os(); }
fn set_os(string name) -> bool { return __set_os(name); }
fn get_time() -> float { return __get_time(); }

fn file_read(string path) -> string { return __file_read(path); }
fn file_write(string path, string format, string content) -> bool { return __file_write(path, format, content); }
fn file_append(string path, string content) -> bool { return __file_append(path, content); }
fn file_exists(string path) -> bool { return __file_exists(path); }
fn file_delete(string path) -> bool { return __file_delete(path); }

fn cls() { __cls(); }
"#
}

fn sys_lib_source() -> &'static str {
    r#"extern "user32.dll" {
    fn MessageBoxA(int hWnd, string text, string caption, int type) as show_popup;
}

extern "kernel32.dll" {
    fn GetTickCount64() -> longint as get_tick_count;
}
"#
}

fn helpers_source() -> &'static str {
    r#"unit Metrics {
    fn double(int value) -> int {
        return value * 2;
    }
}

fn factorial(int n) -> int {
    if (n <= 1) {
        return 1;
    }
    return n * factorial(n - 1);
}

fn sum_array(int[] items) -> int {
    int total = 0;
    for (item in items) {
        total = total + item;
    }
    return total;
}

fn hot_scaled_loop(longint limit) -> longint {
    longint i = 1;
    longint total = 0;
    while (i <= limit) {
        total = total + (i * 2);
        i++;
    }
    return total;
}

fn hot_random_loop(longint limit) -> longint {
    longint i = 1;
    longint total = 0;
    while (i <= limit) {
        total = total + random(1, 9);
        i++;
    }
    return total;
}
"#
}

fn main_source() -> &'static str {
    r#"use <std.zito>
use <sys.zito> as sys
import "helpers.zito"

struct Player {
    string name;
    int hp;
    float speed;
}

enum Mode {
    Idle,
    Running(int),
    Done
}

fn describe_mode(Mode mode) -> string {
    match (mode) {
        Mode.Idle() => {
            return "idle";
        }
        Mode.Running(3) => {
            return "running-three";
        }
        _ => {
            return "other";
        }
    }
}

fn collection_demo() {
    int[] values = [7, 3, 11, 5];
    values.addfirst(1);
    values.addlast(13);

    cout("Sum:", sum_array(values));
    cout("Length:", values.mlength(), "contains 11:", values.contains(11));
    cout("Third item:", values[3]);
    values[3] = 42;
    cout("Third item after write:", values[3]);

    dict<string, int> scores = ["alpha": 10, "beta": 20];
    scores["gamma"] = 30;
    cout("Dict beta:", scores["beta"], "has gamma:", scores.contains("gamma"));
    scores.remove("alpha");
}

fn string_demo() {
    string text = "  Zito Compiler  ";
    cout(text.trim().tolower().replace("compiler", "compiler showcase"));
    cout("Contains Zito:", text.contains("Zito"), "length:", text.length());
    string[] words = "red,green,blue".split(",");
    cout("Split:", words);
}

fn control_flow_demo() {
    for (int i = 1, i <= 3, i++) {
        cout("for:", i);
    }

    int[] walk = [2, 4, 6];
    for (item in walk) {
        cout("foreach:", item);
    }

    int guard = 0;
    while (guard < 2) {
        guard++;
    }

    try {
        cout(walk[99]);
    } catch (err) {
        cout("caught runtime error:", err.contains("Index out of bounds"));
    }
}

fn std_demo() {
    seed_random(12345);
    string real_os = get_os();
    set_os("demo-os");
    cout("set_os:", get_os());
    set_os(real_os);

    cout("Math:", abs(-5), round(3.6), floor(3.6), ceil(3.1), sqrt(81), pow(2, 8));
    cout("Clamp/min/max:", clamp(15, 0, 10), min(4, 9), max(4, 9));
    cout("Random:", random(1, 5));
    cout("OS/time:", get_os(), get_time());

    file_write("zito-notes", "txt", "created");
    file_append("zito-notes.txt", " by Zito");
    cout("File:", file_exists("zito-notes.txt"), file_read("zito-notes.txt"));
    file_delete("zito-notes.txt");
}

fn main() {
    Player hero = Player("Chiro", 100, 2.5);
    hero.hp = hero.hp - 7;

    cout("Zito compiler language showcase");
    cout("Hero:", hero.name, "HP:", hero.hp, "speed:", hero.speed.raw());
    cout("Factorial 6:", factorial(6));
    cout("Unit function:", Metrics.double(21));
    cout("Enum:", describe_mode(Mode.Running(3)));

    collection_demo();
    string_demo();
    control_flow_demo();
    std_demo();

    cout("JIT scaled loop:", hot_scaled_loop(1000));
    cout("JIT random loop:", hot_random_loop(1000));

    if (get_os() == "windows") {
        cout("WinAPI tick:", sys.get_tick_count());
    }
}
"#
}

fn clean_main_source() -> &'static str {
    r#"use <std.zito>

fn main() {
}
"#
}
