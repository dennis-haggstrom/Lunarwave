# WorkManager keeps its jobs in a Room database that Room opens by reflection
# (WorkDatabase_Impl). R8 removed it, and the app crashed at start.
-keep class * extends androidx.room.RoomDatabase { <init>(); }
-keep class androidx.work.impl.WorkDatabase_Impl { *; }
-keep class androidx.work.** { *; }
-keep class app.palantiri.palantiri.ArrivedWorker { *; }
-keep class com.felnanuke.google_cast.** { *; }
