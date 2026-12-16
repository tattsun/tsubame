//! The identifiers tsubame registers with Windows. They were generated at
//! random for tsubame and must never change: they are how an installed copy
//! is found again.

use crate::com::GUID;

/// The COM class of the text service:
/// `{5D2A4971-57DA-45F1-975C-4A413454E9F7}`.
pub const CLSID_TSUBAME: GUID = GUID::from_u128(0x5d2a4971_57da_45f1_975c_4a413454e9f7);

/// [`CLSID_TSUBAME`] as the registry spells it.
pub const CLSID_TSUBAME_TEXT: &str = "{5D2A4971-57DA-45F1-975C-4A413454E9F7}";

/// The language profile (Japanese):
/// `{3517F251-76BE-44A2-81E0-D582196CAE09}`.
pub const PROFILE_TSUBAME: GUID = GUID::from_u128(0x3517f251_76be_44a2_81e0_d582196cae09);

/// The language of the profile: Japanese (Japan).
pub const LANGID_JAPANESE: u16 = 0x0411;

/// The name shown in the input method switcher.
pub const DISPLAY_NAME: &str = "tsubame";

/// Display attribute of text that is typed and not converted yet.
pub const DISPLAY_INPUT: GUID = GUID::from_u128(0xd173179e_6cb0_4b31_bf78_7da4df8b1eac);

/// Display attribute of converted text outside the focused segment.
pub const DISPLAY_CONVERTED: GUID = GUID::from_u128(0x227efd89_cd42_4d28_9972_45968814ed96);

/// Display attribute of the segment whose candidates are being chosen.
pub const DISPLAY_FOCUSED: GUID = GUID::from_u128(0x47f745e6_258b_4c80_868a_b6c55da6b81f);

/// Display attribute of converted text the language model was unsure of,
/// in a live conversion: `{C9D58345-57A9-435A-96EB-96E349E7113F}`.
pub const DISPLAY_UNSURE: GUID = GUID::from_u128(0xc9d58345_57a9_435a_96eb_96e349e7113f);

/// Display attribute of converted text the language model changed:
/// `{6C210F0F-EA36-4517-8717-E1BAA1EAEF12}`.
pub const DISPLAY_MODEL: GUID = GUID::from_u128(0x6c210f0f_ea36_4517_8717_e1baa1eaef12);

/// Display attribute of converted text the language model changed and was
/// unsure of: `{BB8DE285-FD52-48D8-A159-85AD7BFC847C}`.
pub const DISPLAY_MODEL_UNSURE: GUID = GUID::from_u128(0xbb8de285_fd52_48d8_a159_85ad7bfc847c);

/// Display attribute of the focused segment, where it shows what the
/// language model changed: `{E89ABB4D-4007-408E-A352-EA39C1B90804}`.
pub const DISPLAY_FOCUSED_MODEL: GUID = GUID::from_u128(0xe89abb4d_4007_408e_a352_ea39c1b90804);

/// What the candidate window is to an application that draws it itself
/// (`ITfUIElement::GetGUID`): `{4C218512-6FDF-45C5-82AD-E4DC75368D21}`.
pub const ELEMENT_CANDIDATES: GUID = GUID::from_u128(0x4c218512_6fdf_45c5_82ad_e4dc75368d21);

/// The same for the list of suggestions:
/// `{22FBD621-637D-4246-893C-9A0492ADA699}`.
pub const ELEMENT_SUGGESTIONS: GUID = GUID::from_u128(0x22fbd621_637d_4246_893c_9a0492ada699);

/// The window class of the candidate window.
pub const CANDIDATE_WINDOW_CLASS: &str = "TsubameCandidateWindow";

/// The window class of the window that is never shown and receives the
/// timer ticks.
pub const TICKER_WINDOW_CLASS: &str = "TsubameTicker";

/// The preserved key that switches between Japanese and direct input with
/// the key the keyboard layout reports as `VK_KANJI`:
/// `{6D014601-9219-4BEB-996B-7F6A6C562C89}`.
pub const PRESERVED_KANJI: GUID = GUID::from_u128(0x6d014601_9219_4beb_996b_7f6a6c562c89);

/// The preserved key that does the same with Alt+` on a keyboard without
/// a 半角/全角 key: `{6C71D07D-744E-406D-BD35-C092013BBE54}`.
pub const PRESERVED_ALT_GRAVE: GUID = GUID::from_u128(0x6c71d07d_744e_406d_bd35_c092013bbe54);

/// The preserved key Alt+ImeOn (Alt+あ), which the key event sink never
/// sees, Alt being held: `{F16879CC-711C-4E23-A42F-99C1C0383E20}`. What it
/// does is the key table's.
pub const PRESERVED_ALT_IME_ON: GUID = GUID::from_u128(0xf16879cc_711c_4e23_a42f_99c1c0383e20);

/// The preserved key that opens word registration, Ctrl+F7 as in
/// Microsoft IME: `{03FDE4CF-10D6-4696-8924-25B362EBD2F5}`.
pub const PRESERVED_ADD_WORD: GUID = GUID::from_u128(0x03fde4cf_10d6_4696_8924_25b362ebd2f5);

/// The file name of the DLL, for looking the loaded module up by name.
pub const DLL_NAME: &str = "tsubame_tsf.dll";
