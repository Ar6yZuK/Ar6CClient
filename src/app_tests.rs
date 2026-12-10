use std::panic::catch_unwind;

use super::{MyInto, PageType, SetAtomic, ensure_screenshot_page};

#[test]
fn screenshot_page_allows_work_until_the_user_leaves() {
    let page = PageType::Screenshot.as_new_arc_mutex();
    assert!(ensure_screenshot_page(&page).is_ok());

    page.set_atomic(PageType::Main);
    let error = ensure_screenshot_page(&page).unwrap_err();
    assert_eq!(error.to_string(), "Cancelled by user");
}

#[test]
fn poisoned_page_lock_is_not_treated_as_user_cancellation() {
    let page = PageType::Main.as_new_arc_mutex();
    assert!(
        catch_unwind(|| {
            let _guard = page.lock().unwrap();
            panic!("poison page lock");
        })
        .is_err()
    );

    assert!(ensure_screenshot_page(&page).is_ok());
}

#[test]
fn loading_flag_updates_only_when_its_lock_is_healthy() {
    let loading = false.as_new_arc_mutex();
    loading.set_if_unpoisoned(true);
    assert!(*loading.lock().unwrap());
    loading.set_if_unpoisoned(false);
    assert!(!*loading.lock().unwrap());

    assert!(
        catch_unwind(|| {
            let _guard = loading.lock().unwrap();
            panic!("poison loading flag lock");
        })
        .is_err()
    );

    loading.set_if_unpoisoned(true);
    assert!(!*loading.lock().unwrap_err().into_inner());
}
