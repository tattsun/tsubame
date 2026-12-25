//! The input menu's words are the Windows settings window's where it has
//! the same control, as a Mac writes them (`tsubame-settings`'s
//! `mac_label`: no access keys, "…" for "..."), and its messages are the
//! macOS settings app's.

use tsubame_imk::menu;
use tsubame_settings::host::HostError;
use tsubame_settings::settings::System;
use tsubame_settings::text::{Lang, T, host_error_on, mac_label};

#[test]
fn the_menu_says_what_the_settings_window_says() {
    let ja = Lang::Ja;
    assert_eq!(menu::PRIVATE, T::GroupPrivateMode.get(ja));
    assert_eq!(menu::CLEAR_HISTORY, mac_label(T::ClearHistory.get(ja)));
    assert_eq!(menu::CLEAR_LEARNING, mac_label(T::ClearLearning.get(ja)));
    assert_eq!(menu::CLEAR_HISTORY_QUESTION, T::ClearHistoryConfirm.get(ja));
    assert_eq!(
        menu::CLEAR_LEARNING_QUESTION,
        T::ClearLearningConfirm.get(ja)
    );
    assert_eq!(menu::HISTORY_CLEARED, T::ClearHistoryDone.get(ja));
    assert_eq!(menu::LEARNING_CLEARED, T::ClearLearningDone.get(ja));
    assert_eq!(menu::CANCEL, T::Cancel.get(ja));
    // Windows has the item in the menu of the taskbar's input indicator,
    // which its settings window names.
    let windows = format!("「{}」", menu::PRESENTING);
    assert!(T::SuggestHistoryHelp.get(ja).contains(&windows));
}

#[test]
fn a_failure_is_told_as_the_settings_app_tells_it() {
    let mac = |error| host_error_on(Lang::Ja, System::MacOs, error);
    assert_eq!(menu::LOST, mac(HostError::Lost));
    assert_eq!(menu::STARTING, mac(HostError::Starting));
    assert_eq!(menu::NO_USER_DATA, mac(HostError::NoUserData));
    assert_eq!(menu::TOO_OLD, mac(HostError::TooOld));
    assert_eq!(menu::FAILED, mac(HostError::Other));
}
