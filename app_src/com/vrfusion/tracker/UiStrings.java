package com.vrfusion.tracker;

import android.content.Context;
import android.content.res.Configuration;
import android.content.res.Resources;

import java.util.Locale;

/** Android string resources with the existing Control Center language override. */
final class UiStrings {
    private static final Locale RUSSIAN = new Locale("ru");
    private final Context base;
    private Resources resources;
    private boolean en;

    UiStrings(Context base) {
        this.base = base;
    }

    synchronized String get(int id, Object... args) {
        boolean desiredEn = VRFusionService.langEn;
        if (resources == null || en != desiredEn) {
            Configuration config = new Configuration(base.getResources().getConfiguration());
            config.setLocale(desiredEn ? Locale.ENGLISH : RUSSIAN);
            resources = base.createConfigurationContext(config).getResources();
            en = desiredEn;
        }
        return args.length == 0 ? resources.getString(id) : resources.getString(id, args);
    }
}
