-keep class com.luna.luna.MainActivity { *; }
-keep class com.luna.luna.LunaNativeBridge { *; }
-keep class com.luna.luna.ProviderVpnObserver { *; }
-keep class com.luna.luna.LunaForegroundTaskService { *; }
-keep class com.luna.luna.LunaKeepaliveService { *; }
-keep class com.luna.luna.LunaProactiveReceiver { *; }
-keep class com.luna.luna.LunaProactiveWorker { *; }
-keep class com.luna.luna.LunaBootReceiver { *; }
-keep class com.luna.luna.LunaBootResyncWorker { *; }
-keep class com.luna.luna.LunaDetachedTaskWorker { *; }
-keep class com.luna.luna.LunaNotificationReplyReceiver { *; }

# Keep RoomDatabase & WorkManager reflective classes intact under R8 fullMode.
-keep class * extends androidx.room.RoomDatabase {
    <init>();
}
-keep class androidx.work.impl.WorkDatabase { *; }
-keep class androidx.work.impl.WorkDatabase_Impl { *; }
-keep class * extends androidx.work.ListenableWorker {
    public <init>(android.content.Context, androidx.work.WorkerParameters);
}
-keep class * extends androidx.work.Worker {
    public <init>(android.content.Context, androidx.work.WorkerParameters);
}
-keep class * extends androidx.startup.Initializer {
    <init>();
}
-keep class androidx.work.WorkManagerInitializer { *; }
