// MF Suporte (r17): bloco "Ligar a distância" das Configurações e a caixa da instalação. Imagens em test/telas/.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/mf_preparo.dart';
import 'package:flutter_hbb/desktop/pages/install_page.dart';
import 'package:flutter_hbb/generated_bridge.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';

const _naoPreparar = 'Não preparar';
const _ligar = 'Pode ser ligado a distância';
const _sempre = 'Fica sempre ligado';
const _hibernar = 'Hibernar em vez de desligar';
const _instalar = 'Preparar este computador para ser ligado a distância';
const _aplicado = 'Aplicado.';
const _reiniciar = 'Aplicado. Vale depois de reiniciar o computador.';
const _semServico = 'O serviço do MF Suporte não respondeu. Tente de novo.';
const _devolucao = 'Ainda não foi possível devolver todas as configurações. '
    'O programa tenta de novo sozinho.';
const _parcial =
    'Aplicado, menos o hibernar: este Windows não permite hibernar.';

Map<String, String> _textos() {
  final r = <String, String>{};
  final re = RegExp(r'^\s*\("((?:[^"\\]|\\.)*)", "((?:[^"\\]|\\.)*)"\),');
  for (final l in File('../src/lang/pt_BR.rs').readAsLinesSync()) {
    final m = re.firstMatch(l);
    if (m != null && m[2]!.isNotEmpty) r[m[1]!] = m[2]!;
  }
  return r;
}

String _resposta(
        {String modo = '',
        bool hibernar = false,
        bool aplicando = false,
        String? situacao = 'nenhum',
        String? motivo,
        bool reiniciar = false,
        bool modoAplicado = false,
        bool devolucaoPendente = false,
        bool bateria = false}) =>
    jsonEncode({
      'modo': modo,
      'hibernar': hibernar,
      'aplicando': aplicando,
      'situacao': aplicando ? null : situacao,
      'motivo': motivo,
      'reiniciar': reiniciar,
      'modo_aplicado': modoAplicado,
      'devolucao_pendente': devolucaoPendente,
      'bateria': bateria,
    });

class _Binding extends Fake implements RustdeskImpl {
  final textos = _textos();
  final pedidos = <String>[];
  final instalacoes = <String>[];
  String consulta = '';
  String mudanca = '';

  @override
  Future<String> mainGetCommon({required String key, dynamic hint}) async {
    if (!key.startsWith('mf-preparo')) return '';
    pedidos.add(key);
    return key == 'mf-preparo' ? consulta : mudanca;
  }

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
    instalacoes.add(options);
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

  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    await _fontes();
  });

  setUp(() {
    binding.pedidos.clear();
    binding.instalacoes.clear();
    binding.consulta = _resposta();
    binding.mudanca = _resposta();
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
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
  }

  Widget bloco({bool habilitado = true}) => Scaffold(
        body: SingleChildScrollView(
          child: Card(
            margin: const EdgeInsets.all(15),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: MfPreparo(habilitado: habilitado),
            ),
          ),
        ),
      );

  /// Tira o bloco da tela: o relógio dele não pode sobrar para o teste seguinte.
  Future<void> desmontar(WidgetTester tester) =>
      tester.pumpWidget(const SizedBox());

  Future<void> imagem(String nome) => expectLater(
      find.byType(MaterialApp), matchesGoldenFile('telas/$nome.png'));

  String? modo(WidgetTester tester) => tester
      .widget<Radio<String>>(find.byType(Radio<String>).first)
      .groupValue;

  const tamanho = Size(540, 360);

  testWidgets('começa em "Não preparar" e sem linha de situação',
      (tester) async {
    await montar(tester, bloco(), tamanho);
    expect(binding.pedidos, ['mf-preparo']);
    for (final texto in [_naoPreparar, _ligar, _sempre, _hibernar]) {
      expect(find.text(texto), findsOneWidget);
    }
    expect(modo(tester), '');
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).value, isFalse);
    expect(find.textContaining('Aplicado'), findsNothing);
    expect(find.textContaining('Em notebook'), findsNothing);
    await imagem('preparo-nada-540');
  });

  testWidgets('escolher pede ao serviço e acompanha até aplicar',
      (tester) async {
    await montar(tester, bloco(), tamanho);
    binding.pedidos.clear();
    binding.mudanca = _resposta(modo: 'ligar', aplicando: true);
    binding.consulta = _resposta(modo: 'ligar', situacao: 'reiniciar');
    await tester.tap(find.text(_ligar));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(binding.pedidos, ['mf-preparo-mudar:{"modo":"ligar"}']);
    expect(modo(tester), 'ligar');
    expect(find.text('Aplicando…'), findsOneWidget);

    await tester.pump(const Duration(seconds: 1));
    await tester.pump(const Duration(milliseconds: 300));
    expect(binding.pedidos.last, 'mf-preparo');
    expect(find.text(_reiniciar), findsOneWidget);
    await imagem('preparo-reiniciar-540');
    final total = binding.pedidos.length;
    await tester.pump(const Duration(seconds: 10));
    expect(binding.pedidos.length, total, reason: 'parou de consultar');
  });

  testWidgets('hibernar é outra opção: não muda o modo', (tester) async {
    binding.consulta = _resposta(modo: 'sempre', situacao: 'aplicado');
    await montar(tester, bloco(), tamanho);
    expect(find.text(_aplicado), findsOneWidget);
    binding.mudanca =
        _resposta(modo: 'sempre', hibernar: true, situacao: 'aplicado');
    await tester.tap(find.text(_hibernar));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(binding.pedidos.last, 'mf-preparo-mudar:{"hibernar":true}');
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).value, isTrue);
    expect(modo(tester), 'sempre');
  });

  testWidgets('com o cadeado fechado mostra, mas não muda', (tester) async {
    binding.consulta = _resposta(modo: 'ligar', situacao: 'aplicado');
    await montar(tester, bloco(habilitado: false), tamanho);
    expect(modo(tester), 'ligar');
    await tester.tap(find.text(_naoPreparar));
    await tester.tap(find.text(_hibernar));
    await tester.pump();
    expect(binding.pedidos, ['mf-preparo']);
    // Abriu o cadeado: consulta de novo e libera.
    await montar(tester, bloco(), tamanho);
    expect(binding.pedidos, ['mf-preparo', 'mf-preparo']);
  });

  testWidgets('sem resposta do serviço, avisa e tenta de novo',
      (tester) async {
    binding.consulta = '';
    await montar(tester, bloco(), tamanho);
    expect(find.text(_semServico), findsOneWidget);
    await tester.tap(find.text(_ligar));
    await tester.pump();
    expect(binding.pedidos.where((p) => p != 'mf-preparo'), isEmpty);
    binding.consulta = _resposta();
    await tester.pump(const Duration(seconds: 1));
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.text(_semServico), findsNothing);
    await desmontar(tester);
  });

  for (final (motivo, texto) in [
    ('sem_cabo', 'sem placa de rede por cabo'),
    ('sem_funcao', 'a placa de rede não tem essa função'),
    ('sem_hibernar', 'este Windows não permite hibernar'),
    ('erro', 'erro ao aplicar'),
    ('outro', 'erro ao aplicar'),
  ]) {
    testWidgets('motivo $motivo', (tester) async {
      binding.consulta =
          _resposta(modo: 'ligar', situacao: 'falhou', motivo: motivo);
      await montar(tester, bloco(), tamanho);
      expect(find.text('Não foi possível: $texto'), findsOneWidget);
    });
  }

  testWidgets('clicar de novo depois de falhar volta a consultar',
      (tester) async {
    binding.consulta =
        _resposta(modo: 'ligar', situacao: 'falhou', motivo: 'erro');
    await montar(tester, bloco(), tamanho);
    expect(find.text('Não foi possível: erro ao aplicar'), findsOneWidget);
    binding.pedidos.clear();
    binding.mudanca = _resposta(modo: 'ligar', aplicando: true);
    binding.consulta = _resposta(modo: 'ligar', situacao: 'aplicado');
    // Na própria bolinha, que já está marcada: o toque é da linha.
    await tester.tap(find.byType(Radio<String>).at(1), warnIfMissed: false);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(binding.pedidos, ['mf-preparo-mudar:{"modo":"ligar"}']);
    expect(find.text('Aplicando…'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    await tester.pump(const Duration(milliseconds: 300));
    expect(binding.pedidos.last, 'mf-preparo');
    expect(find.text(_aplicado), findsOneWidget);
  });

  testWidgets('devolução pendente aparece mesmo com tudo desmarcado',
      (tester) async {
    binding.consulta = _resposta(devolucaoPendente: true);
    await montar(tester, bloco(), tamanho);
    expect(modo(tester), '');
    expect(find.text(_devolucao), findsOneWidget);
    await imagem('preparo-devolucao-540');
  });

  for (final (reiniciar, texto) in [
    (false, _parcial),
    (true, '$_parcial Vale depois de reiniciar o computador.'),
  ]) {
    testWidgets('modo aplicado sem o hibernar (reiniciar: $reiniciar)',
        (tester) async {
      binding.consulta = _resposta(
          modo: 'ligar',
          hibernar: true,
          situacao: 'falhou',
          motivo: 'sem_hibernar',
          reiniciar: reiniciar,
          modoAplicado: true);
      await montar(tester, bloco(), tamanho);
      expect(find.text(texto), findsOneWidget);
      expect(find.textContaining('Não foi possível'), findsNothing);
    });
  }

  for (final (nome, tamanho, tema) in [
    ('360', const Size(360, 420), MyTheme.lightTheme),
    ('540', const Size(540, 360), MyTheme.lightTheme),
    ('escuro-540', const Size(540, 360), MyTheme.darkTheme),
  ]) {
    testWidgets('notebook: aviso da energia, sem estouro em $nome',
        (tester) async {
      binding.consulta = _resposta(
          modo: 'sempre',
          hibernar: true,
          situacao: 'falhou',
          motivo: 'sem_hibernar',
          reiniciar: true,
          modoAplicado: true,
          bateria: true);
      await montar(tester, bloco(), tamanho, tema: tema);
      expect(find.textContaining('Vale só na tomada'), findsOneWidget);
      await imagem('preparo-notebook-$nome');
    });
  }

  for (final (nome, tamanho) in [
    ('800', const Size(800, 572)),
    ('1366', const Size(1366, 740)),
  ]) {
    testWidgets('instalação em $nome: a caixa começa desmarcada e cabe',
        (tester) async {
      await montar(tester, const InstallPageBody(), tamanho);
      final caixa = find.descendant(
          of: find.ancestor(
              of: find.text(_instalar), matching: find.byType(Row)),
          matching: find.byType(Checkbox));
      expect(tester.widget<Checkbox>(caixa).value, isFalse);
      // O botão continua cabendo sem rolar.
      expect(tester.getRect(find.text('Aceitar e Instalar')).bottom,
          lessThan(tamanho.height));
      await tester.tap(find.text(_instalar));
      await tester.pump(const Duration(milliseconds: 300));
      expect(tester.widget<Checkbox>(caixa).value, isTrue);
      expect(binding.instalacoes, isEmpty);
      await imagem('instalar-preparar-$nome');
    });
  }
}
