//! How a program that used the graphics card ends. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::process::{Command, exit};

use heaven_gpu::Gpu;

unsafe extern "C" {
    fn atexit(what: extern "C" fn()) -> i32;
}

/// Stands for the driver, which clears away what its own thread still works with.
extern "C" fn driver() {
    std::process::abort();
}

/// Pictures that were whole used to end in a crash when their shaders were new.
#[test]
fn a_program_ends_with_its_own_answer_and_not_with_the_driver_clearing_up() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    if let Some(how) = std::env::var_os("HEAVEN_LEAVES") {
        // SAFETY: the function stays as long as the program.
        unsafe { atexit(driver) };
        let gpu = Gpu::new(None).unwrap();
        print!("still told");
        if how == "closed" {
            drop(gpu);
        }
        exit(3);
    }
    for how in ["closed", "open"] {
        let it = Command::new(std::env::current_exe().unwrap()).arg("--nocapture").env("HEAVEN_LEAVES", how).output().unwrap();
        assert_eq!(it.status.code(), Some(3), "{how}: {it:?}");
        assert!(String::from_utf8_lossy(&it.stdout).contains("still told"));
    }
}
