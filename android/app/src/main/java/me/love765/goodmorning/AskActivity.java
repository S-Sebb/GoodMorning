package me.love765.goodmorning;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.res.ColorStateList;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.OpenableColumns;
import android.text.TextUtils;
import android.view.Gravity;
import android.widget.ImageView;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.ImageButton;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;

/** A small dialog over the home screen for asking the secretary from the chat widget, with files as in the browser. */
public class AskActivity extends Activity {
    private static final int PICK = 1;
    /** Opened from the chat widget's not-sent message, with its conversation's ID: start from that message and its files. */
    static final String RESEND = "resend";
    /** Opened from the chat widget's unlink row, with that request's number: the confirmation comes first. */
    static final String CONFIRM = "confirm";
    /** The conversation this draft continues, and its title; kept when the dialog is recreated, whatever syncs meanwhile. */
    private String chat, title;
    /** Whether the user ticked or cleared "Start a new conversation" themselves. */
    private boolean chosen;
    private final List<Attachment> attachments = new ArrayList<>();
    private boolean sending;
    private Palette palette;
    /** One ID per draft, kept until it is sent, so sending it again after an unclear failure is not a second message. */
    private String draft;
    /** What the last attempt sent; a change after it is an edit and gets a new ID, which the server requires. */
    private String attempted;
    /** Picked files whose names and sizes are still being read; Send waits for them. */
    private ArrayList<Uri> pending;

    /**
     * The one send in flight. It outlives a dialog recreated by rotation or a dark-mode switch, which binds to it again
     * instead of offering Send for the same draft. Touched on the UI thread only.
     */
    private static final class Sending {
        final String draft;
        final List<Attachment> files;
        AskActivity screen;

        Sending(String draft, List<Attachment> files, AskActivity screen) {
            this.draft = draft;
            this.files = files;
            this.screen = screen;
        }
    }

    private static Sending inFlight;

    @Override
    protected void attachBaseContext(Context base) {
        super.attachBaseContext(Language.apply(base));
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        chosen = state != null && state.getBoolean("chosen");  // The checkbox itself comes back with the views.
        draft = state == null ? Attachment.newId() : state.getString("draft", Attachment.newId());
        attempted = state == null ? null : state.getString("attempted");
        if (state != null) {
            try {
                JSONArray saved = new JSONArray(state.getString("attachments", "[]"));
                for (int i = 0; i < saved.length(); i++) attachments.add(Attachment.from(saved.getJSONObject(i)));
            } catch (JSONException ignored) {
                // Written by onSaveInstanceState below, so always readable.
            }
        }
        String token = Api.token(this);
        if (token == null) {
            startActivity(new Intent(this, LinkActivity.class));
            finish();
            return;
        }
        setContentView(R.layout.ask);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        getWindow().setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
        // The card's own width, fixed: a wrap-content dialog measured wrapping text wider than it laid it out,
        // clipping what follows it (Not now under a two-line confirm button).
        getWindow().setLayout(Math.min(findViewById(R.id.card).getMinimumWidth(),
                getResources().getDisplayMetrics().widthPixels), ViewGroup.LayoutParams.WRAP_CONTENT);
        style();
        JSONObject latest = Sync.cached(this).optJSONObject("chat");
        String latestId = latest == null || latest.optString("id").isEmpty() ? null : latest.optString("id");
        String resendTo = getIntent().getStringExtra(RESEND);
        if (state != null) {
            chat = state.getString("chat");
            title = state.getString("title");
        } else {
            chat = resendTo != null ? resendTo : latestId;
            title = chat != null && chat.equals(latestId) ? latest.optString("title") : "";
        }
        String chat = this.chat;
        TextView conversation = findViewById(R.id.conversation);
        JSONObject secretary = Sync.cached(this).optJSONObject("secretary");
        String name = secretary == null || secretary.isNull("name") || secretary.optString("name").isEmpty()
                ? getString(R.string.chat_name_default) : secretary.optString("name");
        ((TextView) findViewById(R.id.heading)).setText(getString(R.string.ask_heading, name));
        portrait(secretary);
        CheckBox fresh = findViewById(R.id.fresh);
        JSONObject unsent = state == null && resendTo != null && resendTo.equals(latestId)
                ? latest.optJSONObject("undelivered") : null;
        if (unsent != null) resend(unsent);
        JSONObject confirm = latest == null ? null : latest.optJSONObject("confirm");
        if (confirm != null && getIntent().getIntExtra(CONFIRM, -1) == confirm.optInt("seq") && latestId != null) {
            confirm(token, latestId, confirm);
        }
        if (chat == null) {
            conversation.setText(R.string.ask_starts_new);
            fresh.setVisibility(View.GONE);
        } else {
            fresh.setOnCheckedChangeListener((box, checked) -> conversation.setText(checked
                    ? getString(R.string.ask_starts_new) : getString(R.string.ask_continues, title)));
            conversation.setText(getString(R.string.ask_continues, title));
            // After 15 minutes away a settled conversation starts fresh, as in the browser, once the server confirms
            // it is still settled. It can still be continued, and the user's own choice stands.
            if (Sync.current(this, Sync.cached(this)) == null) {
                fresh.setOnClickListener(view -> chosen = true);
                Context app = getApplicationContext();
                new Thread(() -> {
                    JSONObject now = Sync.run(app) ? Sync.cached(app).optJSONObject("chat") : null;
                    boolean start = now != null && chat.equals(now.optString("id")) && Sync.current(app, Sync.cached(app)) == null;
                    runOnUiThread(() -> {
                        if (start && !chosen && !isFinishing()) fresh.setChecked(true);
                    });
                }).start();
            }
        }
        EditText text = findViewById(R.id.text);
        TextView status = findViewById(R.id.status);
        Button send = findViewById(R.id.send);
        findViewById(R.id.cancel).setOnClickListener(view -> finish());
        findViewById(R.id.attach).setOnClickListener(view -> startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), PICK));
        if (state != null) status.setText(state.getCharSequence("status"));
        if (inFlight != null && inFlight.draft.equals(draft)) {
            // Recreated while this draft is being sent: show that send rather than offering a second one.
            inFlight.screen = this;
            attachments.clear();
            attachments.addAll(inFlight.files);
            busy(true);
        } else {
            showAttachments();
        }
        ArrayList<Uri> unread = state == null ? null : state.<Uri>getParcelableArrayList("pending");
        if (unread != null) resolve(unread);  // Recreated while reading picked files: read them again.
        send.setOnClickListener(view -> {
            String message = text.getText().toString().trim();
            if (message.isEmpty() && attachments.isEmpty()) return;
            String target = fresh.isChecked() ? null : chat;
            StringBuilder content = new StringBuilder(message).append('\n').append(target);
            for (Attachment file : attachments) content.append('\n').append(file.id);
            if (attempted != null && !attempted.contentEquals(content)) draft = Attachment.newId();
            attempted = content.toString();
            status.setText("");
            Sending operation = inFlight = new Sending(draft, new ArrayList<>(attachments), this);
            busy(true);
            send(getApplicationContext(), token, operation, message, target);
        });
    }

    /**
     * The change the widget's row stands for. Only a tap on its button sends the confirmation, which the server
     * accepts once, while the request is still open; Not now changes nothing.
     */
    private void confirm(String token, String chat, JSONObject request) {
        View panel = findViewById(R.id.confirm_panel);
        TextView status = findViewById(R.id.status);
        TextView apply = findViewById(R.id.confirm_apply);
        String change = Widgets.change(this, request);
        String setting = request.optString("setting");
        ((TextView) findViewById(R.id.confirm_title)).setText(getString(R.string.confirm_title, change));
        ((TextView) findViewById(R.id.confirm_body)).setText("language".equals(setting) ? R.string.confirm_body_language
                : "device_notifications_off".equals(setting) ? R.string.confirm_body_notifications : R.string.confirm_body_unlink);
        apply.setText(change);
        apply.setFilterTouchesWhenObscured(true);  // Never a tap passed through an overlay.
        panel.setVisibility(View.VISIBLE);
        findViewById(R.id.confirm_later).setOnClickListener(view -> panel.setVisibility(View.GONE));
        Context app = getApplicationContext();  // Strings come from this screen, in the website language.
        int seq = request.optInt("seq");
        apply.setOnClickListener(view -> {
            apply.setEnabled(false);
            new Thread(() -> {
                String result;
                boolean settled = true, changed = false;
                try {
                    Api.confirm(app, token, chat, seq);
                    result = getString(R.string.confirm_done);
                    changed = true;
                } catch (Api.Failure failure) {
                    // Refused: no longer open. A server error may be retried with another tap.
                    settled = failure.status < 500;
                    result = getString(settled ? R.string.confirm_failed : R.string.confirm_retry);
                } catch (JSONException refused) {
                    result = getString(R.string.confirm_failed);
                } catch (IOException offline) {
                    result = getString(R.string.ask_failed);
                    settled = false;  // It may not have arrived: the button stays for another tap.
                }
                if (settled) {
                    Sync.run(app);  // The row goes once the request is used; an unlinked phone shows the link prompt.
                    Widgets.updateAll(app);
                }
                String shown = result;
                boolean done = settled, success = changed;
                runOnUiThread(() -> {
                    if (success) status.setTextColor(palette.ink);  // Red is for problems.
                    panel.setVisibility(done ? View.GONE : View.VISIBLE);
                    apply.setEnabled(!done);
                    status.setText(shown);
                });
            }).start();
        });
    }

    /** Fills in the message that wasn't sent. Its files are already on the server; one deleted since is left out, and said so. */
    private void resend(JSONObject unsent) {
        chosen = true;  // It goes back to its own conversation, never a fresh one.
        ((EditText) findViewById(R.id.text)).setText(unsent.optString("text"));
        JSONArray files = unsent.optJSONArray("attachments");
        List<String> removed = new ArrayList<>();
        for (int i = 0; files != null && i < files.length(); i++) {
            JSONObject file = files.optJSONObject(i);
            if (file.optBoolean("removed")) {
                removed.add(file.optString("name"));
                continue;
            }
            try {
                attachments.add(Attachment.from(new JSONObject().put("uri", "").put("name", file.optString("name"))
                        .put("size", file.optLong("size")).put("id", file.optString("id")).put("uploaded", true)));
            } catch (JSONException ignored) {
                // Only strings and numbers.
            }
        }
        ((TextView) findViewById(R.id.status)).setText(removed.isEmpty() ? getString(R.string.ask_resend)
                : getString(R.string.ask_resend_removed, TextUtils.join(", ", removed)));
    }

    /** Uploads each file, then sends the message, on its own thread; the result goes to whichever dialog shows it then. */
    private static void send(Context app, String token, Sending operation, String message, String target) {
        new Thread(() -> {
            Context words = Language.apply(app);
            String error = null;
            String sent = target;
            try {
                // Each file goes up first, as in the browser; one already uploaded is not sent again on a retry.
                List<String> ids = new ArrayList<>();
                for (Attachment file : operation.files) {
                    if (!file.uploaded) {
                        Api.upload(app, token, file, open(app, file));
                        file.uploaded = true;
                    }
                    ids.add(file.id);
                }
                sent = Api.chat(app, token, operation.draft, message, target, ids).optString("chat", target);
            } catch (Attachment.Unreadable unreadable) {
                error = words.getString(R.string.ask_unreadable, unreadable.file.name);
            } catch (Api.Failure failure) {
                error = failure.status == 403 ? words.getString(R.string.ask_unlinked)
                        : failure.error.isEmpty() ? words.getString(R.string.ask_failed) : failure.error;
            } catch (IOException | JSONException offline) {
                error = words.getString(R.string.ask_failed);
            }
            String problem = error, conversation = sent;
            new Handler(Looper.getMainLooper()).post(() -> {
                inFlight = null;
                AskActivity screen = operation.screen;
                if (problem == null) {
                    Sync.markSent(app, conversation);
                    Toast.makeText(words, R.string.ask_sent, Toast.LENGTH_LONG).show();
                    if (screen != null) screen.finish();
                } else if (screen != null && !screen.isFinishing()) {
                    // The message and its files stay, so the user can send again or remove a file first.
                    ((TextView) screen.findViewById(R.id.status)).setText(problem);
                    screen.busy(false);
                } else {
                    // The dialog was closed (or is closing) while sending, so its draft is gone too.
                    Toast.makeText(words, R.string.ask_failed_closed, Toast.LENGTH_LONG).show();
                }
            });
        }).start();
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        if (inFlight != null && inFlight.screen == this) inFlight.screen = null;
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putBoolean("chosen", chosen);
        out.putString("draft", draft);
        out.putString("attempted", attempted);
        out.putString("chat", chat);
        out.putString("title", title);
        out.putParcelableArrayList("pending", pending);
        TextView status = findViewById(R.id.status);
        if (status != null) out.putCharSequence("status", status.getText());
        JSONArray saved = new JSONArray();
        try {
            for (Attachment file : attachments) saved.put(file.json());
        } catch (JSONException ignored) {
            // Only strings and numbers.
        }
        out.putString("attachments", saved.toString());
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICK || result != RESULT_OK || data == null) return;
        ArrayList<Uri> picked = new ArrayList<>();
        if (data.getClipData() != null) {
            for (int i = 0; i < data.getClipData().getItemCount(); i++) picked.add(data.getClipData().getItemAt(i).getUri());
        } else if (data.getData() != null) {
            picked.add(data.getData());
        }
        resolve(picked);
    }

    private void resolve(List<Uri> picked) {
        pending = new ArrayList<>(picked);
        controls();
        Context app = getApplicationContext();
        new Thread(() -> {
            // Each file's name and size come from its app, which can be slow; the limits apply back on the UI thread.
            List<Object[]> found = new ArrayList<>();
            for (Uri uri : picked) {
                String name = uri.getLastPathSegment();
                long size = -1;
                try (Cursor row = app.getContentResolver().query(uri,
                        new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}, null, null, null)) {
                    if (row != null && row.moveToFirst()) {
                        if (!row.isNull(0)) name = row.getString(0);
                        if (!row.isNull(1)) size = row.getLong(1);
                    }
                } catch (RuntimeException unreadable) {
                    // Reported below like a file without a size.
                }
                found.add(new Object[] {uri, name, size});
            }
            runOnUiThread(() -> add(found));
        }).start();
    }

    /** Picked files join the message with the browser's limits; when several can't, the first reason shows. */
    private void add(List<Object[]> found) {
        if (isFinishing() || isDestroyed()) return;  // A recreated dialog reads its pending files itself.
        pending = null;
        String problem = null;
        for (Object[] file : found) {
            String name = (String) file[1];
            long size = (Long) file[2];
            String refused = size < 0 ? getString(R.string.ask_unreadable, Attachment.uploadName(name))  // An upload needs its exact size up front.
                    : size > Attachment.MAX_BYTES ? getString(R.string.ask_too_large)
                    : attachments.size() >= Attachment.MAX_FILES ? getString(R.string.ask_too_many) : null;
            if (refused == null) attachments.add(Attachment.picked(file[0].toString(), name, size));
            else if (problem == null) problem = refused;
        }
        ((TextView) findViewById(R.id.status)).setText(problem == null ? "" : problem);
        showAttachments();
    }

    private static InputStream open(Context app, Attachment file) throws Attachment.Unreadable {
        try {
            InputStream in = app.getContentResolver().openInputStream(Uri.parse(file.uri));
            if (in != null) return in;
        } catch (FileNotFoundException | SecurityException unreadable) {
            // Reported as below.
        }
        throw new Attachment.Unreadable(file);
    }

    /** While sending, the files and buttons wait, as in the browser. */
    private void busy(boolean now) {
        sending = now;
        showAttachments();
    }

    /** Send and Attach wait while a send runs or picked files are still being read. */
    private void controls() {
        boolean waiting = sending || pending != null;
        for (int id : new int[] {R.id.send, R.id.attach}) {
            findViewById(id).setEnabled(!waiting);
            findViewById(id).setAlpha(waiting ? 0.45f : 1);  // The palette's custom backgrounds have no disabled look.
        }
    }

    /** One row per file, its name and size as the browser shows them, with × to remove it. */
    private void showAttachments() {
        LinearLayout list = findViewById(R.id.attachments);
        list.removeAllViews();
        float density = getResources().getDisplayMetrics().density;
        for (Attachment file : attachments) {
            LinearLayout row = new LinearLayout(this);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setBackground(rounded(palette.surface, palette.border, 14 * density, density));
            row.setPadding(Math.round(14 * density), 0, 0, 0);
            LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT);
            place.topMargin = Math.round(8 * density);
            TextView label = new TextView(this);
            label.setText(file.name + " · " + Attachment.size(file.size));
            label.setTextColor(palette.ink);
            label.setTextSize(14);
            label.setSingleLine(true);
            label.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            row.addView(label, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
            Button remove = new Button(this, null, 0, android.R.style.Widget_Material_Button_Borderless);
            remove.setText("×");
            remove.setTextSize(18);
            remove.setTextColor(palette.muted);
            remove.setMinWidth(0);
            remove.setMinimumWidth(Math.round(48 * density));
            remove.setContentDescription(getString(R.string.ask_remove, file.name));
            remove.setEnabled(!sending);
            remove.setOnClickListener(view -> {
                attachments.remove(file);
                showAttachments();
            });
            row.addView(remove, new LinearLayout.LayoutParams(Math.round(48 * density), Math.round(48 * density)));
            list.addView(row, place);
        }
        // As in the browser: the limits note appears with the first file, and a long list scrolls (max-height 150px)
        // so Cancel and Send stay on screen.
        findViewById(R.id.upload_note).setVisibility(attachments.isEmpty() ? View.GONE : View.VISIBLE);
        list.measure(View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED),
                View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
        int most = Math.round(160 * density);
        View scroll = findViewById(R.id.attachments_scroll);
        scroll.getLayoutParams().height = list.getMeasuredHeight() > most ? most : ViewGroup.LayoutParams.WRAP_CONTENT;
        scroll.requestLayout();
        controls();
    }

    /** The website's look in the account's day or night scheme, as in the chat widget. */
    private void style() {
        Palette p = palette = Palette.now(this);
        float density = getResources().getDisplayMetrics().density;
        findViewById(R.id.card).setBackground(rounded(p.paper, p.border, 24 * density, density));
        findViewById(R.id.text).setBackground(rounded(p.surface, p.border, 16 * density, density));
        ((EditText) findViewById(R.id.text)).setTextColor(p.ink);
        ((EditText) findViewById(R.id.text)).setHintTextColor(p.muted);
        ((TextView) findViewById(R.id.label)).setTextColor(p.muted);
        ((TextView) findViewById(R.id.heading)).setTextColor(p.ink);
        ((TextView) findViewById(R.id.conversation)).setTextColor(p.muted);
        CheckBox fresh = findViewById(R.id.fresh);
        fresh.setTextColor(p.ink);
        fresh.setButtonTintList(ColorStateList.valueOf(p.accent));
        Button send = findViewById(R.id.send);
        send.setBackground(rounded(p.ink, p.ink, 22 * density, density));
        send.setTextColor(p.surface);
        ((Button) findViewById(R.id.cancel)).setTextColor(p.muted);
        ((ImageButton) findViewById(R.id.attach)).setImageTintList(ColorStateList.valueOf(p.ink));
        ((TextView) findViewById(R.id.upload_note)).setTextColor(p.muted);
        findViewById(R.id.portrait).setBackground(circle(p.wash));
        findViewById(R.id.confirm_panel).setBackground(rounded(p.surface, p.border, 14 * density, density));
        ((TextView) findViewById(R.id.confirm_title)).setTextColor(p.ink);
        ((TextView) findViewById(R.id.confirm_body)).setTextColor(p.muted);
        ((Button) findViewById(R.id.confirm_later)).setTextColor(p.accent);
        TextView apply = findViewById(R.id.confirm_apply);
        apply.setBackground(rounded(p.accent, p.accent, 22 * density, density));
        apply.setTextColor(p.surface);
    }

    private static GradientDrawable rounded(int fill, int stroke, float radius, float density) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(fill);
        shape.setStroke(Math.round(density), stroke);
        shape.setCornerRadius(radius);
        return shape;
    }

    private static GradientDrawable circle(int fill) {
        GradientDrawable shape = new GradientDrawable();
        shape.setShape(GradientDrawable.OVAL);
        shape.setColor(fill);
        return shape;
    }

    private void portrait(JSONObject secretary) {
        String avatar = secretary == null ? "f1" : secretary.optString("avatar", "f1");
        ImageView view = findViewById(R.id.portrait);
        java.io.File custom = new java.io.File(getFilesDir(), "portrait.png");
        Bitmap image = "custom".equals(avatar) && custom.exists() ? BitmapFactory.decodeFile(custom.getPath()) : null;
        if (image != null) view.setImageBitmap(image);
        else view.setImageResource("f2".equals(avatar) ? R.drawable.portrait_f2 : "m1".equals(avatar) ? R.drawable.portrait_m1
                : "m2".equals(avatar) ? R.drawable.portrait_m2 : R.drawable.portrait_f1);
    }
}
