-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class uniffi.dwell_core.** { *; }
-dontwarn java.awt.**
# Code Scanner's Firebase 16.1 dependency discovers these constructors by reflection.
-keep class * implements com.google.firebase.components.ComponentRegistrar { void <init>(); }
-keep,allowshrinking interface com.google.firebase.components.ComponentRegistrar
