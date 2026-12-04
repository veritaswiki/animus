# Keep kotlinx.serialization serializers & models intact under R8 minification
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt

-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class wiki.veritas.animus.protocol.**$$serializer { *; }
-keepclassmembers class wiki.veritas.animus.protocol.** {
    *** Companion;
}
-keepclasseswithmembers class wiki.veritas.animus.protocol.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# OkHttp / Okio optional platform classes
-dontwarn org.bouncycastle.**
-dontwarn org.conscrypt.**
-dontwarn org.openjsse.**
-dontwarn javax.annotation.**
