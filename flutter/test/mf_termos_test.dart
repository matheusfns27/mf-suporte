// MF Suporte (r15): tela do aceite dos termos e caixa "Li e aceito" na instalação. Imagens em test/telas/.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/mf_termos.dart';
import 'package:flutter_hbb/desktop/pages/install_page.dart';
import 'package:flutter_hbb/generated_bridge.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:window_manager/window_manager.dart';

Map<String, String> _textos() {
  final r = <String, String>{};
  final re = RegExp(r'^\s*\("((?:[^"\\]|\\.)*)", "((?:[^"\\]|\\.)*)"\),');
  for (final l in File('../src/lang/pt_BR.rs').readAsLinesSync()) {
    final m = re.firstMatch(l);
    if (m != null && m[2]!.isNotEmpty) r[m[1]!] = m[2]!;
  }
  return r;
}

class _Binding extends Fake implements RustdeskImpl {
  final textos = _textos();
  int instalacoes = 0;

  @override
  bool mainIsInstalled({dynamic hint}) => false;

  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      textos[name] ?? name;

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';

  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';

  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';

  @override
  bool isDisableAb({dynamic hint}) => true;

  @override
  bool isDisableAccount({dynamic hint}) => false;

  @override
  bool isDisableGroupPanel({dynamic hint}) => true;

  @override
  String mainGetAppNameSync({dynamic hint}) => 'MFSuporte';

  @override
  String installInstallPath({dynamic hint}) => r'C:\Program Files\MFSuporte';

  @override
  String installInstallOptions({dynamic hint}) => jsonEncode(
      {'STARTMENUSHORTCUTS': '1', 'DESKTOPSHORTCUTS': '1', 'PRINTER': '0'});

  @override
  bool installShowRunWithoutInstall({dynamic hint}) => false;

  @override
  Future<void> installInstallMe(
      {required String options, required String path, dynamic hint}) async {
    instalacoes++;
  }
}

Future<void> _fontes() async {
  final raiz = Platform.environment['FLUTTER_ROOT'];
  if (raiz == null) return;
  for (final (familia, arquivo) in [
    ('Roboto', 'Roboto-Regular.ttf'),
    ('MaterialIcons', 'MaterialIcons-Regular.otf'),
  ]) {
    final f = File('$raiz/bin/cache/artifacts/material_fonts/$arquivo');
    if (!f.existsSync()) continue;
    final dados = f.readAsBytesSync();
    await (FontLoader(familia)
          ..addFont(Future.value(ByteData.view(dados.buffer))))
        .load();
  }
}

void main() {
  final binding = _Binding();
  final aceites = <String>[];
  var recusas = 0;
  var grava = true;

  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    await _fontes();
  });

  setUp(() {
    aceites.clear();
    recusas = 0;
    grava = true;
    binding.instalacoes = 0;
  });

  Future<void> montar(WidgetTester tester, Widget tela, Size tamanho,
      {ThemeData? tema}) async {
    tester.view.physicalSize = tamanho;
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: (tema ?? MyTheme.lightTheme)
          .copyWith(visualDensity: VisualDensity.compact),
      home: tela,
    ));
    await tester.pumpAndSettle();
  }

  Widget pagina({bool instalado = false}) => MfTermosPagina(
        instalado: instalado,
        aoAceitar: (nome) async {
          aceites.add(nome);
          return grava;
        },
        aoRecusar: () => recusas++,
      );

  Future<void> imagem(String nome) => expectLater(
      find.byType(MaterialApp), matchesGoldenFile('telas/$nome.png'));

  bool liberado(WidgetTester tester, String texto) =>
      tester
          .widget<ButtonStyleButton>(find.ancestor(
              of: find.text(texto),
              matching: find.byWidgetPredicate((w) => w is ButtonStyleButton)))
          .onPressed !=
      null;

  testWidgets('caixa começa desmarcada e segura o botão; aceite leva o nome',
      (tester) async {
    await montar(tester, pagina(), const Size(640, 520));
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).value, isFalse);
    expect(liberado(tester, 'Aceitar e continuar'), isFalse);
    expect(find.textContaining('já está instalado'), findsNothing);
    await imagem('termos-abertura-640');

    await tester.tap(find.byType(Checkbox));
    await tester.enterText(find.byType(TextField), 'Maria, Padaria X');
    await tester.pumpAndSettle();
    await imagem('termos-marcado-640');
    await tester.tap(find.text('Aceitar e continuar'));
    await tester.pump();
    expect(aceites, ['Maria, Padaria X']);
    expect(recusas, 0);
  });

  testWidgets('Não aceito não grava nada', (tester) async {
    await montar(tester, pagina(), const Size(640, 520));
    await tester.tap(find.text('Não aceito'));
    await tester.pumpAndSettle();
    expect(recusas, 1);
    expect(aceites, isEmpty);
  });

  testWidgets('fechar a janela vale como não aceitar', (tester) async {
    await montar(tester, pagina(), const Size(640, 520));
    for (final l in windowManager.listeners) {
      l.onWindowClose();
    }
    expect(recusas, 1);
    expect(aceites, isEmpty);
  });

  testWidgets('se não gravar, avisa e deixa tentar de novo', (tester) async {
    grava = false;
    await montar(tester, pagina(), const Size(640, 520));
    await tester.tap(find.byType(Checkbox));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Aceitar e continuar'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Não foi possível guardar'), findsOneWidget);
    expect(liberado(tester, 'Aceitar e continuar'), isTrue);
  });

  for (final (nome, tamanho, tema) in [
    ('640', const Size(640, 520), MyTheme.lightTheme),
    ('escuro-640', const Size(640, 520), MyTheme.darkTheme),
    ('480', const Size(480, 360), MyTheme.lightTheme),
    ('1366', const Size(1366, 768), MyTheme.lightTheme),
  ]) {
    testWidgets('PC que já tinha o programa: aviso sem estouro em $nome',
        (tester) async {
      await montar(tester, pagina(instalado: true), tamanho, tema: tema);
      expect(find.textContaining('já está instalado'), findsOneWidget);
      expect(find.text('Não aceito'), findsOneWidget);
      await imagem('termos-instalado-$nome');
    });
  }

  for (final (nome, tamanho) in [
    ('800', const Size(800, 572)),
    ('1366', const Size(1366, 740)),
  ]) {
    testWidgets('instalação em $nome só libera com a caixa marcada',
        (tester) async {
      await montar(tester, const InstallPageBody(), tamanho);
      expect(liberado(tester, 'Aceitar e Instalar'), isFalse);
      // O botão tem de caber sem rolar.
      expect(tester.getRect(find.text('Aceitar e Instalar')).bottom,
          lessThan(tamanho.height));
      await imagem('instalar-$nome');
      final caixa = find.descendant(
          of: find.byType(MfTermosAceite), matching: find.byType(Checkbox));
      await tester.tap(caixa);
      await tester.pumpAndSettle();
      expect(liberado(tester, 'Aceitar e Instalar'), isTrue);
      expect(binding.instalacoes, 0);
    });
  }
}
