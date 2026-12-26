package me.love765.goodmorning;

import android.app.Activity;
import android.appwidget.AppWidgetManager;
import android.content.ComponentName;
import android.content.Context;
import android.os.Bundle;

import java.util.ArrayList;
import java.util.List;

/**
 * Debug builds only, for tests/android: `am start -n me.love765.goodmorning/.TestHooks` with
 * `--es pin Chat` (ask the launcher to place that widget), `--es departed <chat> --ei ago <minutes>`
 * (the user left that conversation so long ago; `--ei replied_ago <minutes>` its last reply came so long ago), `--ez sync true` (fetch the summary, redraw the widgets)
 * and `--es race <id>,<id> --es date <date>` (tap those rows, sync and mark a chat message sent, all at once, as two widgets
 * and a sync can).
 */
public class TestHooks extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        String serverUrl = getIntent().getStringExtra("server_url");
        if (serverUrl != null && !serverUrl.trim().isEmpty()) {
            Server.set(this, serverUrl.trim());
        }
        String pin = getIntent().getStringExtra("pin");
        if (pin != null) {
            getSystemService(AppWidgetManager.class).requestPinAppWidget(
                    new ComponentName(this, Widgets.class.getName() + "$" + pin), null, null);
        }
        String departed = getIntent().getStringExtra("departed");
        if (departed != null) {
            Sync.departed(this, departed, System.currentTimeMillis() - getIntent().getIntExtra("ago", 0) * 60_000L);
            if (getIntent().hasExtra("replied_ago")) {
                Sync.repliedAt(this, departed, System.currentTimeMillis() - getIntent().getIntExtra("replied_ago", 0) * 60_000L);
            }
        }
        if (getIntent().getBooleanExtra("sync", false)) Sync.inBackground(this);
        String race = getIntent().getStringExtra("race");
        if (race != null) {
            Context app = getApplicationContext();
            String date = getIntent().getStringExtra("date");
            List<Runnable> work = new ArrayList<>();
            for (String id : race.split(",")) work.add(() -> Ticks.tap(app, id, date, true));
            work.add(() -> Sync.run(app));
            work.add(() -> Sync.markSent(app, null));
            for (Runnable step : work) new Thread(step).start();
        }
        finish();
    }
}
