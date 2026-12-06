# AAPT keeps the manifest components and constructors. JNI also resolves these names.
-keep class com.luna.luna.LunaNativeBridge { *; }
-keep class com.luna.luna.ProviderVpnObserver { *; }

# Keep RoomDatabase & WorkManager reflective classes intact under R8 fullMode.
-keep class * extends androidx.room.RoomDatabase {
    <init>();
}
-keep class androidx.work.impl.WorkDatabase { *; }
-keep class androidx.work.impl.WorkDatabase_Impl { *; }
-keep class * extends androidx.work.ListenableWorker {
    public <init>(android.content.Context, androidx.work.WorkerParameters);
}
-keep class * extends androidx.work.InputMerger {
    public <init>();
}
-keep class * extends androidx.startup.Initializer {
    <init>();
}
-keep class androidx.work.WorkManagerInitializer { *; }
