# models/

모델 가중치는 git에 올리지 않습니다. 구글 드라이브(링크는 따로 공유)의 `ivs_models_<날짜>.zip`을 **레포 루트에서** 풀면 이 폴더 아래에 들어옵니다.

```
models/
  cell/<모델 id>/      meta.json + 가중치 (model.pt 등)
  sorting/<모델 id>/
```

- 앱은 `models/<도구>/` 아래 폴더마다 `meta.json`을 읽어 모델 목록을 만듭니다.
- 배포 빌드(`scripts/build_<도구>.ps1`)는 `models/<도구>/`를 exe 안에 넣으므로, 이 폴더가 없으면 빌드가 실패합니다.
- 포함된 모델은 가짜 데이터셋으로 만든 **초도 모델**입니다(정확도 평가용 아님).
