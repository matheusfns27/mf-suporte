// MF Suporte (r14): Entrar/Sair no rodapé e "Adicionar dispositivo". Roda no job "conferir-telas" do workflow do
// Windows, que também guarda as imagens de test/telas/. Nenhum pedido sai daqui: o painel é simulado.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/widgets/mf_tela_inicial.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/generated_bridge.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';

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

class _Binding extends Fake implements RustdeskImpl {
  final textos = _textos();
  final pedidos = <Map<String, dynamic>>[];
  int statusAdicionar = 201;
  Map<String, dynamic> respostaAdicionar = {'id': '123456789'};
  String _caminho = '';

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
    _caminho = '$method ${Uri.parse(url).path}';
    pedidos.add({
      'pedido': _caminho,
      'corpo': body == null || body.isEmpty ? null : jsonDecode(body)
    });
  }

  @override
  Future<String?> mainGetHttpStatus(
      {required String url, dynamic hint}) async {
    final adicionar = _caminho == 'post /api/dispositivos';
    return jsonEncode({
      'headers': {'content-type': 'application/json; charset=utf-8'},
      'status_code': adicionar ? statusAdicionar : 200,
      'body': jsonEncode(adicionar
          ? respostaAdicionar
          : {
              'grupos': [
                {'id': 3, 'nome': 'Clientes'},
                {'id': 7, 'nome': 'Igreja São João'},
              ]
            }),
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

  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    await _fontes();
  });

  void conta({String nome = '', bool admin = false}) {
    gFFI.userModel.userName.value = nome;
    gFFI.userModel.displayName.value = '';
    gFFI.userModel.isAdmin.value = admin;
  }

  setUp(() {
    binding.pedidos.clear();
    binding.statusAdicionar = 201;
    binding.respostaAdicionar = {'id': '123456789'};
    mfBuscaAberta.value = false;
  });

  /// Coluna esquerda de 200 px como na tela inicial e, à direita, a faixa de 32 px onde fica o botão.
  Future<void> abrir(WidgetTester tester, Size tamanho,
      {ThemeData? tema}) async {
    tester.view.physicalSize = tamanho;
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    addTearDown(gFFI.dialogManager.dismissAll);
    await tester.pumpWidget(MaterialApp(
      navigatorKey: globalKey,
      debugShowCheckedModeBanner: false,
      // Densidade do Windows: no teste a plataforma padrão é outra e a imagem sairia diferente do programa.
      theme: (tema ?? MyTheme.lightTheme)
          .copyWith(visualDensity: VisualDensity.compact),
      home: Scaffold(
        body: Row(children: [
          Builder(
              builder: (c) => Container(
                    width: 200,
                    color: Theme.of(c).colorScheme.background,
                    child: const Column(children: [
                      Expanded(child: SizedBox()),
                      MfContaRodape(),
                    ]),
                  )),
          const VerticalDivider(width: 1),
          const Expanded(
              child: Align(
                  alignment: Alignment.topRight,
                  child: Padding(
                      padding: EdgeInsets.only(top: 100, right: 12),
                      child: SizedBox(
                          height: 32,
                          child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [MfBotaoAdicionar()]))))),
        ]),
      ),
    ));
    await tester.pumpAndSettle();
  }

  Future<void> imagem(String nome) => expectLater(
      find.byType(MaterialApp), matchesGoldenFile('telas/$nome.png'));

  Future<void> esperarToast(WidgetTester tester) async {
    await tester.pump(const Duration(seconds: 4));
    await tester.pumpAndSettle();
  }

  testWidgets('deslogado mostra Entrar e o botão de adicionar', (tester) async {
    conta();
    await abrir(tester, const Size(1366, 768));
    expect(find.text('Entrar'), findsOneWidget);
    expect(find.text('Sair'), findsNothing);
    expect(find.text('Adicionar dispositivo'), findsOneWidget);
    await imagem('deslogado-1366');
  });

  for (final (nome, tamanho) in [
    ('1920', const Size(1920, 1080)),
    ('1366', const Size(1366, 768)),
    ('800', const Size(800, 600)),
  ]) {
    testWidgets('logado em $nome: usuário, Sair e adicionar', (tester) async {
      conta(nome: 'usuario', admin: true);
      await abrir(tester, tamanho);
      expect(find.text('usuario'), findsOneWidget);
      expect(find.text('Sair'), findsOneWidget);
      expect(find.text('Entrar'), findsNothing);
      expect(find.text('Adicionar dispositivo'), findsOneWidget);
      await imagem('logado-$nome');
    });
  }

  testWidgets('tema escuro e nome comprido não estouram', (tester) async {
    conta(nome: 'usuario.com.nome.muito.comprido.mesmo', admin: true);
    await abrir(tester, const Size(800, 600), tema: MyTheme.darkTheme);
    await imagem('logado-escuro-800');
  });

  testWidgets('busca aberta em janela estreita deixa só o ícone',
      (tester) async {
    conta(nome: 'usuario', admin: true);
    await abrir(tester, const Size(800, 600));
    mfBuscaAberta.value = true;
    await tester.pumpAndSettle();
    expect(find.text('Adicionar dispositivo'), findsNothing);
    expect(find.byIcon(Icons.add), findsOneWidget);
  });

  testWidgets('técnico não vê o botão de adicionar', (tester) async {
    conta(nome: 'tecnico');
    await abrir(tester, const Size(1366, 768));
    expect(find.byIcon(Icons.add), findsNothing);
    expect(find.text('Sair'), findsOneWidget);
  });

  testWidgets('Sair pede confirmação', (tester) async {
    conta(nome: 'usuario', admin: true);
    await abrir(tester, const Size(1366, 768));
    await tester.tap(find.text('Sair'));
    await tester.pumpAndSettle();
    expect(find.text('Tem certeza que deseja sair?'), findsOneWidget);
    expect(gFFI.userModel.isLogin, isTrue);
  });

  testWidgets('adicionar: confere o ID, envia ID, nome e grupo e fecha',
      (tester) async {
    conta(nome: 'usuario', admin: true);
    await abrir(tester, const Size(800, 600));
    await tester.tap(find.text('Adicionar dispositivo'));
    await tester.pumpAndSettle();
    expect(binding.pedidos.map((p) => p['pedido']),
        ['get /api/dispositivos/opcoes']);
    await imagem('janela-800');

    await tester.tap(find.text('Adicionar'));
    await tester.pumpAndSettle();
    expect(find.text('Informe o ID do dispositivo.'), findsOneWidget);
    expect(binding.pedidos.length, 1);

    final campos = find.byType(TextField);
    await tester.enterText(campos.at(0), '123456789');
    await tester.enterText(campos.at(1), 'Caixa 1');
    // Digitar letra a letra até a lista ficar vazia não pode quebrar o campo.
    for (final t in ['i', 'ig', 'igx', 'não existe']) {
      await tester.enterText(campos.at(2), t);
      await tester.pump();
      expect(tester.takeException(), isNull, reason: t);
    }
    await tester.tap(find.text('Adicionar'));
    await tester.pumpAndSettle();
    expect(find.text('Escolha um grupo da lista.'), findsOneWidget);
    expect(binding.pedidos.length, 1);

    await tester.enterText(campos.at(2), 'igreja');
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    await imagem('janela-filtro-800');
    await tester.tap(find.text('Igreja São João').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Adicionar'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(binding.pedidos.last, {
      'pedido': 'post /api/dispositivos',
      'corpo': {'rustdesk_id': '123456789', 'nome': 'Caixa 1', 'grupo_id': 7}
    });
    await esperarToast(tester);
    expect(find.byType(CustomAlertDialog), findsNothing);
  });

  testWidgets('recusa do painel aparece na janela e ela continua aberta',
      (tester) async {
    conta(nome: 'usuario', admin: true);
    binding.statusAdicionar = 409;
    binding.respostaAdicionar = {
      'error': 'Este ID já está cadastrado na empresa'
    };
    await abrir(tester, const Size(800, 600));
    await tester.tap(find.text('Adicionar dispositivo'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).at(0), '123456789');
    await tester.tap(find.text('Adicionar'));
    await tester.pumpAndSettle();
    expect(binding.pedidos.last['corpo'],
        {'rustdesk_id': '123456789', 'nome': '', 'grupo_id': null});
    expect(find.byType(CustomAlertDialog), findsOneWidget);
    expect(find.textContaining('cadastrado na empresa'), findsOneWidget);
    await imagem('janela-erro-800');
  });
}
