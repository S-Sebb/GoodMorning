package me.love765.goodmorning;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;

import org.junit.Test;

import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.Map;

public class WebActivityTest {
    @Test
    public void selectsClipDataForXiaomiSingleAndMultiplePickers() {
        // Xiaomi MIUI / HyperOS gallery often returns even a single photo in ClipData with data == null.
        assertEquals(Collections.singletonList("content://miui/1"),
                WebActivity.selectPicked(Collections.singletonList("content://miui/1"), null, false));
        assertEquals(Collections.singletonList("content://miui/1"),
                WebActivity.selectPicked(Collections.singletonList("content://miui/1"), null, true));
        // Multi-file selection keeps order, drops nulls and duplicates, and ignores mirrored single data.
        assertEquals(Arrays.asList("content://a/1", "content://a/2"),
                WebActivity.selectPicked(Arrays.asList(null, "content://a/1", "content://a/1", "content://a/2"),
                        "content://a/1", true));
        // Single-file inputs (such as avatar upload) cap to the first picked URI.
        assertEquals(Collections.singletonList("content://a/1"),
                WebActivity.selectPicked(Arrays.asList("content://a/1", "content://a/2"), null, false));
    }

    @Test
    public void fallsBackToSingleUriWhenClipDataIsAbsentOrEmpty() {
        assertEquals(Collections.singletonList("content://doc/1"),
                WebActivity.selectPicked(null, "content://doc/1", true));
        assertEquals(Collections.singletonList("content://doc/1"),
                WebActivity.selectPicked(Collections.emptyList(), "content://doc/1", true));
        assertEquals(Collections.singletonList("content://doc/1"),
                WebActivity.selectPicked(Collections.singletonList(null), "content://doc/1", false));
        assertEquals(Collections.emptyList(), WebActivity.selectPicked(null, null, true));
    }

    @Test
    public void normalizesAcceptTypesAndChoosesPrimaryMimeType() {
        Map<String, String> extMap = new HashMap<>();
        extMap.put("png", "image/png");
        extMap.put("jpg", "image/jpeg");

        // Unrestricted chat file inputs (<input type="file" multiple>).
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(null, extMap::get));
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(new String[] {""}, extMap::get));
        assertEquals("*/*", WebActivity.primaryMimeType(new String[0]));

        // Avatar upload (<input type="file" accept="image/png,image/jpeg,image/webp">).
        String[] avatar = WebActivity.normalizeAcceptTypes(
                new String[] {"image/png", "image/jpeg", "image/webp"}, extMap::get);
        assertArrayEquals(new String[] {"image/png", "image/jpeg", "image/webp"}, avatar);
        assertEquals("image/*", WebActivity.primaryMimeType(avatar));

        // Comma-separated string and file extensions.
        String[] fromComma = WebActivity.normalizeAcceptTypes(new String[] {" .PNG , .jpg "}, extMap::get);
        assertArrayEquals(new String[] {"image/png", "image/jpeg"}, fromComma);
        assertEquals("image/*", WebActivity.primaryMimeType(fromComma));

        // Mixed major types use */* as the primary type with EXTRA_MIME_TYPES carrying both.
        String[] mixed = WebActivity.normalizeAcceptTypes(new String[] {"image/png", "application/pdf"}, extMap::get);
        assertArrayEquals(new String[] {"image/png", "application/pdf"}, mixed);
        assertEquals("*/*", WebActivity.primaryMimeType(mixed));

        // Single MIME type uses itself directly.
        assertEquals("application/pdf", WebActivity.primaryMimeType(new String[] {"application/pdf"}));

        // Unknown extension or */* falls back to unrestricted */* so valid files are never hidden.
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(new String[] {".unknown"}, extMap::get));
        assertArrayEquals(new String[0], WebActivity.normalizeAcceptTypes(new String[] {"image/png", "*/*"}, extMap::get));
    }

    @Test
    public void extractsOnlyHostSessionCookieForAuthWebActivity() {
        assertEquals("__Host-GoodMorning=abc123",
                AuthWebActivity.extractSessionCookie("GoodMorningLanguage=en; __Host-GoodMorning=abc123; GoodMorningColor=soft"));
        assertEquals(null, AuthWebActivity.extractSessionCookie("GoodMorningLanguage=en; GoodMorningColor=soft"));
        assertEquals(null, AuthWebActivity.extractSessionCookie("__Host-GoodMorning=; GoodMorningLanguage=en"));
        assertEquals(null, AuthWebActivity.extractSessionCookie(null));
    }
}
