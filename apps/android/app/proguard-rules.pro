# TLPack Android Release R8 / ProGuard Rules
# Keep dead-code & resource shrinking active (~14 MB arm64 APK) while disabling obfuscation so
# Google Play Protect & open-source reviewers can inspect class/method names transparently.
-dontobfuscate

# Keep Android entry-point components
-keep class com.amrizaladhetiya.tlpack.MainActivity { *; }
-keep class com.amrizaladhetiya.tlpack.service.OverlayService { *; }
-keep class com.amrizaladhetiya.tlpack.capture.ProjectionConsentActivity { *; }

# Keep ViewBinding generated classes
-keep class com.amrizaladhetiya.tlpack.databinding.** { *; }

# Keep bundled Google ML Kit Text Recognition classes & JNI entrypoints
-keep class com.google.mlkit.** { *; }
-keep class com.google.android.libraries.vision.** { *; }
-dontwarn com.google.mlkit.**
-dontwarn com.google.android.gms.**
-dontwarn com.google.android.libraries.vision.**
-dontwarn javax.annotation.**
-dontwarn org.checkerframework.**
