package com.vrfusion.tracker;

public final class UiLanguageChoiceTest {
    public static void main(String[] args) {
        for (UiLanguageChoice choice : UiLanguageChoice.values()) {
            if (UiLanguageChoice.fromStored(choice.storedValue()) != choice)
                throw new AssertionError("legacy preference round-trip");
            for (boolean phoneEnglish : new boolean[]{false,true}) {
                boolean expected = choice == UiLanguageChoice.SYSTEM ? phoneEnglish : choice == UiLanguageChoice.ENGLISH;
                if (choice.english(phoneEnglish) != expected) throw new AssertionError("language selection");
            }
        }
        if (UiLanguageChoice.SYSTEM.storedValue() != null) throw new AssertionError("system must clear override");
        System.out.println("UiLanguageChoiceTest PASS");
    }
}
