# Rune Android host JNI (RegisterNatives / callbacks) and Android framework entry points.
-keep class dev.rune.** { *; }
-dontwarn org.jetbrains.annotations.**

# GoodMorning Android JNI bridge, entry points, widgets, services, and receivers.
-keep class me.love765.goodmorning.GmBridge { *; }
-keep class me.love765.goodmorning.WebActivity { *; }
-keep class me.love765.goodmorning.AuthWebActivity { *; }
-keep class me.love765.goodmorning.Launcher { *; }
-keep class me.love765.goodmorning.Widgets { *; }
-keep class me.love765.goodmorning.Widgets$* { *; }
-keep class me.love765.goodmorning.Reminders { *; }
-keep class me.love765.goodmorning.ListService { *; }
-keep class me.love765.goodmorning.SyncJob { *; }
-keep class me.love765.goodmorning.UpdateJob { *; }
-keep class me.love765.goodmorning.UpdateActivity { *; }
