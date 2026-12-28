// MF Suporte (r16): "Ligar computador remotamente" no menu do botão direito e a janela que acompanha o pedido. Roda
// no job "conferir-telas" do workflow do Windows. Nenhum pedido sai daqui: o painel é simulado.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/mf_ligar.dart';
import 'package:flutter_hbb/common/widgets/peer_card.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/generated_bridge.dart';
import 'package:flutter_hbb/models/peer_model.dart';
import 'package:flutter_hbb/models/peer_tab_model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';

const _item = 'Ligar computador remotamente';
const _enviando = 'Enviando o sinal…';
const _enviado = 'Sinal enviado. Aguardando o computador ligar…';
const _naoRespondeu = 'O computador não respondeu.';
const _naoSaiu = 'Nenhum computador da rede enviou o sinal. Tente de novo.';
const _semPainel = 'Não foi possível falar com o painel agora. Tente de novo.';

/// Textos em português lidos do próprio src/lang/pt_BR.rs, para a imagem sair como no programa.
Map<String, String> _textos() {
  final r = <String, String>{};
  final re = RegExp(r'^\s*\("((?:[^"\\]|\\.)*)", "((?:[^"\\]|\\.)*)"\),');
  for (final l in File('../src/lang/pt_BR.rs').readAsLinesSync()) {
    final m = re.firstMatch(l);
    if (m != null && m[2]!.isNotEmpty) r[m[1]!] = m[2]!;
  }
  return r;
}

Map<String, dynamic> _situacao(String situacao, {bool saiu = true}) => {
      'pode': true,
      'motivo': null,
      'pedido': {
        'id': 12,
        'situacao': situacao,
        'pedido_em': '2026-01-01T12:00:00Z',
        'enviado_em': saiu ? '2026-01-01T12:00:14Z' : null,
        'encerrado_em': null,
      },
      'ultimo_ligou_em': null,
    };

class _Binding extends Fake implements RustdeskImpl {
  final textos = _textos();
  final pedidos = <String>[];
  final corpos = <String?>[];
  int statusPost = 202;
  int statusGet = 200;
  Map<String, dynamic> respostaPost = {};
  Map<String, dynamic> respostaGet = {};
  String _metodo = '';

  @override
  Future<String> mainGetPeerOption(
          {required String id, required String key, dynamic hint}) async =>
      '';

  @override
  Future<List<String>> mainGetFav({dynamic hint}) async => [];

  @override
  Future<bool> mainPeerHasPassword({required String id, dynamic hint}) async =>
      false;

  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      textos[name] ?? name;

  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';

  @override
  String mainGetLocalOption({required String key, dynamic hint}) =>
      key == kOptionEnableFlutterHttpOnRust ? 'Y' : '';

  @override
  Future<void> mainSetLocalOption(
      {required String key, required String value, dynamic hint}) async {}

  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';

  @override
  bool isDisableAb({dynamic hint}) => true;

  @override
  bool isDisableAccount({dynamic hint}) => false;

  @override
  bool isDisableGroupPanel({dynamic hint}) => true;

  @override
  Future<String> mainGetApiServer({dynamic hint}) async =>
      'https://painel.exemplo';

  @override
  Future<void> mainHttpRequest(
      {required String url,
      required String method,
      String? body,
      required String header,
      dynamic hint}) async {
    _metodo = method;
    pedidos.add('$method ${Uri.parse(url).path}');
    corpos.add(body);
  }

  @override
  Future<String?> mainGetHttpStatus(
      {required String url, dynamic hint}) async {
    final post = _metodo == 'post';
    return jsonEncode({
      'headers': {'content-type': 'application/json; charset=utf-8'},
      'status_code': post ? statusPost : statusGet,
      'body': jsonEncode(post ? respostaPost : respostaGet),
    });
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
  const post = 'post /api/dispositivos/123456789/ligar';
  const get = 'get /api/dispositivos/123456789/ligar';

  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    await _fontes();
  });

  void conta(String nome) {
    gFFI.userModel.userName.value = nome;
    gFFI.userModel.displayName.value = '';
    gFFI.userModel.isAdmin.value = false;
  }

  setUp(() {
    binding.pedidos.clear();
    binding.corpos.clear();
    binding.statusPost = 202;
    binding.statusGet = 200;
    binding.respostaPost = _situacao('aguardando', saiu: false);
    binding.respostaGet = _situacao('aguardando', saiu: false);
    conta('tecnico');
  });

  /// Abre o menu do botão direito num cartão da aba de grupos.
  Future<void> abrirMenu(WidgetTester tester, {bool online = false}) async {
    tester.view.physicalSize = const Size(1366, 768);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    addTearDown(gFFI.dialogManager.dismissAll);
    final pc = Peer.fromJson({
      'id': '123456789',
      'alias': 'Caixa 1',
      'username': 'usuario',
      'hostname': 'PC-01',
      'platform': 'Windows',
      'device_group_name': 'Clientes',
    });
    pc.online = online;
    await tester.pumpWidget(MaterialApp(
      navigatorKey: globalKey,
      debugShowCheckedModeBanner: false,
      theme:
          MyTheme.lightTheme.copyWith(visualDensity: VisualDensity.compact),
      home: ChangeNotifierProvider<PeerTabModel>.value(
        value: gFFI.peerTabModel,
        child: Scaffold(
          body: Align(
              alignment: Alignment.topLeft,
              child: Padding(
                  padding: const EdgeInsets.all(40),
                  child: SizedBox(
                      width: 220,
                      height: 140,
                      child: MyGroupPeerCard(peer: pc)))),
        ),
      ),
    ));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Caixa 1'), buttons: kSecondaryButton);
    await tester.pumpAndSettle();
  }

  /// A barra de progresso não para: aqui não dá para usar pumpAndSettle.
  Future<void> passar(WidgetTester tester, Duration tempo) async {
    await tester.pump(tempo);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 20));
  }

  Future<void> ligar(WidgetTester tester) async {
    await abrirMenu(tester);
    await tester.ensureVisible(find.text(_item));
    await tester.tap(find.text(_item));
    await tester.pump();
    await passar(tester, const Duration(milliseconds: 500));
  }

  Future<void> imagem(String nome) => expectLater(
      find.byType(MaterialApp), matchesGoldenFile('telas/$nome.png'));

  testWidgets('o item aparece só com o computador desligado e a conta logada',
      (tester) async {
    await abrirMenu(tester);
    expect(find.text(_item), findsOneWidget);
    await imagem('ligar-menu-1366');
    await tester.tapAt(const Offset(1300, 740));
    await tester.pumpAndSettle();

    await abrirMenu(tester, online: true);
    expect(find.text('Conectar 123456789'), findsOneWidget);
    expect(find.text(_item), findsNothing);
    await tester.tapAt(const Offset(1300, 740));
    await tester.pumpAndSettle();

    conta('');
    await abrirMenu(tester);
    expect(find.text('Conectar 123456789'), findsOneWidget);
    expect(find.text(_item), findsNothing);
    expect(binding.pedidos, isEmpty);
  });

  testWidgets('pede, acompanha a cada 5 s e termina quando liga',
      (tester) async {
    await ligar(tester);
    expect(binding.pedidos, [post]);
    expect(binding.corpos, [null], reason: 'POST sem corpo');
    expect(find.text(_enviando), findsOneWidget);

    binding.respostaGet = _situacao('enviado');
    await passar(tester, const Duration(seconds: 5));
    expect(binding.pedidos, [post, get]);
    expect(find.text(_enviado), findsOneWidget);
    await imagem('ligar-aguardando-1366');

    binding.respostaGet = _situacao('ligou');
    await passar(tester, const Duration(seconds: 5));
    expect(find.text('O computador ligou.'), findsOneWidget);
    expect(find.byType(LinearProgressIndicator), findsNothing);
    await passar(tester, const Duration(seconds: 30));
    expect(binding.pedidos, [post, get, get], reason: 'parou de consultar');

    await tester.tap(find.text('Fechar'));
    await tester.pumpAndSettle();
    expect(find.byType(CustomAlertDialog), findsNothing);
  });

  testWidgets('recusa do painel mostra o motivo e não consulta',
      (tester) async {
    const motivo =
        'Não há outro computador ligado na mesma rede para enviar o sinal.';
    binding.statusPost = 409;
    binding.respostaPost = {'error': motivo, 'motivo': 'sem_ajudante'};
    await ligar(tester);
    expect(find.text(motivo), findsOneWidget);
    await imagem('ligar-recusa-1366');
    await passar(tester, const Duration(seconds: 30));
    expect(binding.pedidos, [post]);
    await tester.tap(find.text('Fechar'));
    await tester.pumpAndSettle();
    expect(find.byType(CustomAlertDialog), findsNothing);
  });

  testWidgets('sem resposta: pelo painel e pelo prazo de 5 minutos',
      (tester) async {
    await ligar(tester);
    binding.respostaGet = _situacao('sem_resposta');
    await passar(tester, const Duration(seconds: 5));
    expect(find.text(_naoRespondeu), findsOneWidget);
    expect(find.textContaining('BIOS'), findsOneWidget);
    await imagem('ligar-sem-resposta-1366');
    await tester.tap(find.text('Fechar'));
    await tester.pumpAndSettle();

    binding.pedidos.clear();
    binding.respostaGet = _situacao('enviado');
    await ligar(tester);
    for (var i = 0; i < 60; i++) {
      await passar(tester, const Duration(seconds: 5));
    }
    expect(find.text(_enviado), findsOneWidget);
    await passar(tester, const Duration(seconds: 5));
    expect(find.text(_naoRespondeu), findsOneWidget);
    expect(binding.pedidos.where((p) => p == get).length, 60);
    await tester.tap(find.text('Fechar'));
    await tester.pumpAndSettle();
  });

  testWidgets('sinal que não saiu: pelo painel e pelo prazo de 5 minutos',
      (tester) async {
    await ligar(tester);
    binding.respostaGet = _situacao('sem_resposta', saiu: false);
    await passar(tester, const Duration(seconds: 5));
    expect(find.text(_naoSaiu), findsOneWidget);
    expect(find.text(_naoRespondeu), findsNothing);
    expect(find.textContaining('BIOS'), findsNothing);
    expect(find.byType(LinearProgressIndicator), findsNothing);
    await imagem('ligar-sem-sinal-1366');
    await tester.tap(find.text('Fechar'));
    await tester.pumpAndSettle();

    binding.respostaGet = _situacao('aguardando', saiu: false);
    await ligar(tester);
    for (var i = 0; i < 60; i++) {
      await passar(tester, const Duration(seconds: 5));
    }
    expect(find.text(_enviando), findsOneWidget);
    await passar(tester, const Duration(seconds: 5));
    expect(find.text(_naoSaiu), findsOneWidget);
    expect(find.textContaining('BIOS'), findsNothing);
    await tester.tap(find.text('Fechar'));
    await tester.pumpAndSettle();
  });

  testWidgets('sinal que saiu não volta para "não saiu"', (tester) async {
    await ligar(tester);
    binding.respostaGet = _situacao('enviado');
    await passar(tester, const Duration(seconds: 5));
    binding.respostaGet = _situacao('sem_resposta', saiu: false);
    await passar(tester, const Duration(seconds: 5));
    expect(find.text(_naoRespondeu), findsOneWidget);
    expect(find.text(_naoSaiu), findsNothing);
    await tester.tap(find.text('Fechar'));
    await tester.pumpAndSettle();
  });

  testWidgets('consultas falhando até o prazo mostram o erro genérico',
      (tester) async {
    // Na segunda volta o painel responde só na última consulta: aí vale o que ele disse.
    for (final volta in [false, true]) {
      binding.pedidos.clear();
      binding.statusGet = 500;
      await ligar(tester);
      for (var i = 0; i < 59; i++) {
        await passar(tester, const Duration(seconds: 5));
      }
      if (volta) binding.statusGet = 200;
      await passar(tester, const Duration(seconds: 5));
      expect(find.text(_enviando), findsOneWidget);
      expect(binding.pedidos.where((p) => p == get).length, 60);
      await passar(tester, const Duration(seconds: 5));
      expect(find.text(_semPainel), volta ? findsNothing : findsOneWidget);
      expect(find.text(_naoSaiu), volta ? findsOneWidget : findsNothing);
      await tester.tap(find.text('Fechar'));
      await tester.pumpAndSettle();
    }
  });

  testWidgets('se a janela não abrir, nenhum pedido sai', (tester) async {
    // Sem MaterialApp não há onde mostrar a janela.
    await tester.pumpWidget(const SizedBox());
    await mfLigarComputador('123456789');
    await tester.pump();
    expect(binding.pedidos, isEmpty);
  });

  testWidgets('Fechar e clicar fora fecham a janela e param as consultas',
      (tester) async {
    for (final fora in [false, true]) {
      binding.pedidos.clear();
      await ligar(tester);
      expect(find.byType(CustomAlertDialog), findsOneWidget);
      if (fora) {
        await tester.tapAt(const Offset(1300, 740));
      } else {
        await tester.tap(find.text('Fechar'));
      }
      await tester.pumpAndSettle();
      expect(find.byType(CustomAlertDialog), findsNothing);
      await passar(tester, const Duration(seconds: 30));
      expect(binding.pedidos, [post]);
    }
  });
}
