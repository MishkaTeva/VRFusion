package com.vrfusion.tracker;

/** Existing optional lang_en preference: missing means the phone locale. */
enum UiLanguageChoice {
    SYSTEM, ENGLISH, RUSSIAN;

    static UiLanguageChoice fromStored(Boolean value) {
        return value == null ? SYSTEM : value ? ENGLISH : RUSSIAN;
    }

    Boolean storedValue() {
        return this == SYSTEM ? null : this == ENGLISH;
    }

    boolean english(boolean systemEnglish) {
        return this == SYSTEM ? systemEnglish : this == ENGLISH;
    }
}
