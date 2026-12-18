package io.genoryn.wallet

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// Exact brand and semantic colors from design/assets/tokens.css. No dynamic system colors.
val Success = Color(0xFF34D399)
val Warning = Color(0xFFFBBF24)
val Danger = Color(0xFFF87171)
private val Dark = darkColorScheme(primary = Color.White, onPrimary = Color.Black,
    primaryContainer = Color(0xFF1F1F1F), onPrimaryContainer = Color.White, inversePrimary = Color.Black,
    background = Color.Black, onBackground = Color.White, surface = Color(0xFF0A0A0A), onSurface = Color.White,
    surfaceVariant = Color(0xFF141414), onSurfaceVariant = Color(0xFFA3A3A3), outline = Color(0xFF2B2B2B), outlineVariant = Color(0xFF1F1F1F),
    secondary = Color(0xFFE5E5E5), onSecondary = Color.Black, secondaryContainer = Color(0xFF2B2B2B), onSecondaryContainer = Color.White,
    tertiary = Color(0xFFA3A3A3), onTertiary = Color.Black, tertiaryContainer = Color(0xFF141414), onTertiaryContainer = Color.White,
    inverseSurface = Color(0xFFF5F5F5), inverseOnSurface = Color.Black, surfaceTint = Color.White, scrim = Color.Black,
    surfaceBright = Color(0xFF2B2B2B), surfaceDim = Color.Black, surfaceContainerLowest = Color.Black,
    surfaceContainerLow = Color(0xFF0A0A0A), surfaceContainer = Color(0xFF141414), surfaceContainerHigh = Color(0xFF1F1F1F), surfaceContainerHighest = Color(0xFF2B2B2B),
    error = Danger, onError = Color.Black, errorContainer = Color(0xFF141414), onErrorContainer = Danger)
private val Light = lightColorScheme(primary = Color.Black, onPrimary = Color.White,
    primaryContainer = Color(0xFFE5E5E5), onPrimaryContainer = Color.Black, inversePrimary = Color.White,
    background = Color(0xFFFAFAFA), onBackground = Color.Black, surface = Color.White, onSurface = Color.Black,
    surfaceVariant = Color(0xFFF5F5F5), onSurfaceVariant = Color(0xFF575757), outline = Color(0xFFC9C9C9), outlineVariant = Color(0xFFE5E5E5),
    secondary = Color(0xFF2B2B2B), onSecondary = Color.White, secondaryContainer = Color(0xFFE5E5E5), onSecondaryContainer = Color.Black,
    tertiary = Color(0xFF575757), onTertiary = Color.White, tertiaryContainer = Color(0xFFF5F5F5), onTertiaryContainer = Color.Black,
    inverseSurface = Color(0xFF141414), inverseOnSurface = Color.White, surfaceTint = Color.Black, scrim = Color.Black,
    surfaceBright = Color.White, surfaceDim = Color(0xFFE5E5E5), surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFFAFAFA), surfaceContainer = Color(0xFFF5F5F5), surfaceContainerHigh = Color(0xFFE5E5E5), surfaceContainerHighest = Color(0xFFC9C9C9),
    error = Danger, onError = Color.Black, errorContainer = Color(0xFF141414), onErrorContainer = Danger)

@Composable fun GenorynTheme(dark: Boolean, content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (dark) Dark else Light,
        typography = Typography(
            displayLarge = androidx.compose.ui.text.TextStyle(fontFamily = FontFamily.SansSerif, fontWeight = FontWeight.Medium, fontSize = 48.sp, lineHeight = 54.sp, letterSpacing = (-1.8).sp),
            headlineLarge = androidx.compose.ui.text.TextStyle(fontWeight = FontWeight.Medium, fontSize = 32.sp, lineHeight = 40.sp, letterSpacing = (-1).sp),
            headlineMedium = androidx.compose.ui.text.TextStyle(fontWeight = FontWeight.Medium, fontSize = 26.sp, lineHeight = 34.sp, letterSpacing = (-0.6).sp),
            titleLarge = androidx.compose.ui.text.TextStyle(fontWeight = FontWeight.Medium, fontSize = 20.sp, lineHeight = 28.sp),
            titleMedium = androidx.compose.ui.text.TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 16.sp, lineHeight = 24.sp),
            bodyLarge = androidx.compose.ui.text.TextStyle(fontSize = 16.sp, lineHeight = 25.sp),
            bodyMedium = androidx.compose.ui.text.TextStyle(fontSize = 14.sp, lineHeight = 21.sp),
            labelLarge = androidx.compose.ui.text.TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 14.sp, lineHeight = 21.sp)
        ), content = content)
}

@Composable fun Symbol(name: String, modifier: Modifier = Modifier, color: Color = MaterialTheme.colorScheme.onSurface) {
    Canvas(modifier.size(22.dp)) {
        val scale = size.width / 24f
        fun point(x: Float, y: Float) = Offset(x * scale, y * scale)
        fun line(x: Float, y: Float, a: Float, b: Float) = drawLine(color, point(x,y), point(a,b), 1.6f * scale, StrokeCap.Round)
        fun rect(x: Float,y: Float,w: Float,h: Float,r: Float=2f) = drawRoundRect(color, point(x,y), Size(w*scale,h*scale), CornerRadius(r*scale), style=Stroke(1.6f*scale))
        fun circle(x: Float,y: Float,r: Float) = drawCircle(color,r*scale,point(x,y),style=Stroke(1.6f*scale))
        when(name) {
            "send" -> { line(5f,19f,19f,5f);line(8f,5f,19f,5f);line(19f,5f,19f,16f) }
            "receive" -> { line(19f,5f,5f,19f);line(5f,8f,5f,19f);line(5f,19f,16f,19f) }
            "back" -> { line(19f,12f,5f,12f);line(5f,12f,11f,6f);line(5f,12f,11f,18f) }
            "next" -> { line(9f,6f,15f,12f);line(15f,12f,9f,18f) }
            "wallet" -> { rect(3f,5f,18f,15f);rect(14f,10f,8f,6f);drawCircle(color,scale,point(17f,13f));line(4f,5f,17f,2f) }
            "history" -> { circle(12f,12f,9f);line(12f,6f,12f,12f);line(12f,12f,16f,14f) }
            "lock" -> { rect(5f,10f,14f,11f);drawArc(color,180f,180f,false,point(8f,2f),Size(8f*scale,14f*scale),style=Stroke(1.6f*scale));line(12f,14f,12f,17f) }
            "sun" -> {
                circle(12f, 12f, 4f)
                line(12f, 2f, 12f, 4f); line(12f, 20f, 12f, 22f)
                line(2f, 12f, 4f, 12f); line(20f, 12f, 22f, 12f)
                line(5f, 5f, 6.5f, 6.5f); line(17.5f, 17.5f, 19f, 19f)
                line(5f, 19f, 6.5f, 17.5f); line(17.5f, 6.5f, 19f, 5f)
            }
            "moon" -> {
                val moon = Path().apply {
                    moveTo(10f * scale, 3f * scale)
                    cubicTo(-2f * scale, 6f * scale, 3f * scale, 26f * scale, 16f * scale, 20f * scale)
                    quadraticBezierTo(20f * scale, 18f * scale, 21f * scale, 14f * scale)
                    cubicTo(14f * scale, 17f * scale, 7f * scale, 10f * scale, 10f * scale, 3f * scale)
                    close()
                }
                drawPath(moon, color, style = Stroke(1.6f * scale))
            }
            "shield" -> { val p=Path().apply {moveTo(12f*scale,2f*scale);lineTo(21f*scale,6f*scale);lineTo(19f*scale,15f*scale);quadraticBezierTo(17f*scale,20f*scale,12f*scale,22f*scale);quadraticBezierTo(7f*scale,20f*scale,5f*scale,15f*scale);lineTo(3f*scale,6f*scale);close()};drawPath(p,color,style=Stroke(1.6f*scale));line(8f,12f,11f,15f);line(11f,15f,16f,9f) }
            "settings" -> { line(3f,6f,21f,6f);line(3f,12f,21f,12f);line(3f,18f,21f,18f);rect(7f,3f,4f,6f,1f);rect(15f,9f,4f,6f,1f);rect(5f,15f,4f,6f,1f) }
            "copy" -> { rect(8f,8f,12f,13f);line(15f,4f,4f,4f);line(4f,4f,4f,16f) }
            "qr" -> { rect(3f,3f,7f,7f,0f);rect(14f,3f,7f,7f,0f);rect(3f,14f,7f,7f,0f);line(14f,14f,17f,14f);line(17f,14f,17f,17f);line(21f,14f,21f,21f);line(14f,18f,14f,21f);line(14f,21f,17f,21f) }
            "check" -> { line(5f,12f,10f,17f);line(10f,17f,20f,6f) }
            "close" -> { line(6f,6f,18f,18f);line(18f,6f,6f,18f) }
            "eye" -> { val p=Path().apply{moveTo(2f*scale,12f*scale);quadraticBezierTo(12f*scale,-1f*scale,22f*scale,12f*scale);quadraticBezierTo(12f*scale,25f*scale,2f*scale,12f*scale)};drawPath(p,color,style=Stroke(1.6f*scale));circle(12f,12f,3f) }
            "plus" -> { line(4f,12f,20f,12f);line(12f,4f,12f,20f) }
            "refresh" -> { drawArc(color,35f,285f,false,point(4f,4f),Size(16f*scale,16f*scale),style=Stroke(1.6f*scale));line(20f,3f,20f,9f);line(20f,9f,14f,9f) }
            "book" -> { rect(3f,4f,9f,16f);rect(12f,4f,9f,16f);line(6f,9f,9f,9f);line(15f,9f,18f,9f) }
            "community" -> { circle(9f,7f,4f);circle(17f,8f,3f);rect(2f,14f,14f,7f,3f);line(18f,14f,21f,16f);line(21f,16f,21f,21f) }
            "chat" -> { rect(3f,4f,18f,14f,3f);line(7f,18f,7f,21f);line(7f,21f,11f,18f);line(7f,9f,17f,9f);line(7f,13f,13f,13f) }
            "pulse" -> { line(2f,12f,7f,12f);line(7f,12f,10f,4f);line(10f,4f,14f,20f);line(14f,20f,17f,12f);line(17f,12f,22f,12f) }
            "share" -> { circle(5f,12f,2.5f);circle(18f,5f,2.5f);circle(18f,19f,2.5f);line(7f,11f,16f,6f);line(7f,13f,16f,18f) }
            else -> { circle(12f,12f,9f);line(12f,10f,12f,17f);drawCircle(color,scale,point(12f,7f)) }
        }
    }
}

@Composable fun Headline(title: String, subtitle: String = "") {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(top=6.dp,bottom=8.dp)) {
        Text(title, style=MaterialTheme.typography.headlineLarge, modifier=Modifier.semantics { heading() })
        if(subtitle.isNotEmpty()) Text(subtitle, style=MaterialTheme.typography.bodyMedium, color=MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
@Composable fun Panel(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(MaterialTheme.colorScheme.surface)
        .border(1.dp,MaterialTheme.colorScheme.outlineVariant,RoundedCornerShape(22.dp)).padding(20.dp), verticalArrangement=Arrangement.spacedBy(16.dp), content=content)
}
@OptIn(ExperimentalLayoutApi::class)
@Composable fun SectionTitle(label: String, trailing: (@Composable () -> Unit)? = null) {
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, style = MaterialTheme.typography.titleMedium, modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() })
        trailing?.invoke()
    }
}
/** Two icon buttons, or a field next to a button. Only public labels are measured. */
@Composable internal fun ActionPair(
    firstLabel: String, secondLabel: String, fieldFirst: Boolean = false,
    content: @Composable (Modifier, Modifier) -> Unit
) {
    val measure = rememberTextMeasurer()
    val font = MaterialTheme.typography
    val left = measure.measure(firstLabel, if (fieldFirst) font.bodyLarge else font.labelLarge, softWrap = false).size.width
    val right = measure.measure(secondLabel, font.labelLarge, softWrap = false).size.width
    val density = LocalDensity.current
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val fits = with(density) {
            if (fieldFirst) LayoutFit.sideBySide(constraints.maxWidth, 12.dp.roundToPx(),
                maxOf(152.dp.roundToPx(), left + 36.dp.roundToPx()), maxOf(60.dp.roundToPx(), right + 38.dp.roundToPx()))
            else {
                val buttonWidth = maxOf(left, right) + 70.dp.roundToPx()
                LayoutFit.sideBySide(constraints.maxWidth, 12.dp.roundToPx(), buttonWidth, buttonWidth)
            }
        }
        if (fits) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.Bottom) {
            content(Modifier.weight(1f), if (fieldFirst) Modifier else Modifier.weight(1f))
        } else Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            content(Modifier.fillMaxWidth(), Modifier.fillMaxWidth())
        }
    }
}
@Composable fun ActionButton(label: String, modifier: Modifier=Modifier, primary: Boolean=true, enabled: Boolean=true, icon: String?=null, onClick: () -> Unit) {
    val shape=RoundedCornerShape(14.dp)
    val colors = if(primary) ButtonDefaults.buttonColors() else ButtonDefaults.buttonColors(containerColor=MaterialTheme.colorScheme.surfaceVariant,contentColor=MaterialTheme.colorScheme.onSurface)
    Button(onClick, modifier.defaultMinSize(minHeight=54.dp), enabled=enabled,shape=shape,colors=colors,contentPadding=PaddingValues(horizontal=18.dp,vertical=14.dp)) {
        if(icon!=null) {Symbol(icon,color=if(enabled) (if(primary) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurface) else MaterialTheme.colorScheme.onSurfaceVariant);Spacer(Modifier.width(10.dp))}
        Text(label,style=MaterialTheme.typography.labelLarge, textAlign = TextAlign.Center)
    }
}
@Composable fun IconAction(label:String,icon:String,onClick:()->Unit) { IconButton(onClick,Modifier.size(48.dp).semantics { contentDescription=label }) { Symbol(icon) } }
@Composable fun WalletField(label:String,value:String,onChange:(String)->Unit,modifier:Modifier=Modifier,secret:Boolean=false,multiline:Boolean=false,keyboard:KeyboardType=KeyboardType.Text,enabled:Boolean=true) {
    val labelWidth = rememberTextMeasurer().measure(label, MaterialTheme.typography.bodyLarge, softWrap = false).size.width
    BoxWithConstraints(modifier.fillMaxWidth()) {
        // An oversized floating label can overlap the first editable line.
        val above = labelWidth + with(LocalDensity.current) { 36.dp.roundToPx() } > constraints.maxWidth
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (above) Text(label, Modifier.clearAndSetSemantics {}, style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant)
            val field = if (above) Modifier.semantics { contentDescription = label } else Modifier
            OutlinedTextField(value,onChange,field.fillMaxWidth(),enabled=enabled,
                label=if (above) null else { { Text(label) } }, singleLine=!multiline,minLines=if(multiline)3 else 1,
                visualTransformation=if(secret)PasswordVisualTransformation() else VisualTransformation.None,
                keyboardOptions=KeyboardOptions(keyboardType=if(secret)KeyboardType.Password else keyboard,autoCorrectEnabled=!(secret||multiline)),
                shape=RoundedCornerShape(14.dp),colors=OutlinedTextFieldDefaults.colors(focusedBorderColor=MaterialTheme.colorScheme.onSurface,unfocusedBorderColor=MaterialTheme.colorScheme.outline))
        }
    }
}
@Composable fun DetailRow(label:String,value:String,mono:Boolean=false) {
    Column(Modifier.fillMaxWidth(),verticalArrangement=Arrangement.spacedBy(4.dp)) {
        Text(label,style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value,style=MaterialTheme.typography.bodyLarge,fontFamily=if(mono)FontFamily.Monospace else FontFamily.SansSerif)
    }
}
@Composable fun StatusNote(text:String,icon:String="shield",warning:Boolean=false) {
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(MaterialTheme.colorScheme.surfaceVariant).padding(14.dp).semantics { liveRegion=LiveRegionMode.Polite },horizontalArrangement=Arrangement.spacedBy(10.dp)) {
        Box(Modifier.then(if(warning) Modifier.clip(CircleShape).background(Color(0xFF141414)).padding(4.dp) else Modifier)) { Symbol(icon,color=if(warning)Warning else MaterialTheme.colorScheme.onSurfaceVariant) }
        Text(text,style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant,modifier=Modifier.weight(1f))
    }
}
@Composable fun MenuItem(title:String,subtitle:String="",icon:String="next",onClick:()->Unit) {
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).clickable(onClick=onClick).padding(vertical=14.dp,horizontal=4.dp),verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(14.dp)) {
        Box(Modifier.size(42.dp).clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceVariant),contentAlignment=Alignment.Center){Symbol(icon)}
        Column(Modifier.weight(1f),verticalArrangement=Arrangement.spacedBy(3.dp)){Text(title,style=MaterialTheme.typography.titleMedium);if(subtitle.isNotBlank())Text(subtitle,style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)}
        Symbol("next",color=MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
