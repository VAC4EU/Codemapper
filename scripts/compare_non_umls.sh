#!/bin/bash
# Imports the non-UMLS vocabularies into the local comap-codes, first at the tag
# OLD and then at the tag NEW, saves their codes, hierarchy and concepts from the
# server after each import, and compares them. Writes to target/compare-non-umls/
# With the argument `new`, imports and saves only at NEW, and compares with the
# saved tables of OLD.
set -euo pipefail
SIDES=${1:-old new}
OLD=non-umls-print-codes
NEW=non-umls-generate-py
R=$(cd "$(dirname "$0")/.." && pwd)
S=$R/target/compare-non-umls
mkdir -p $S/cmp
API=http://127.0.0.1:3000/vocabularies
# the same database as codes_database_url in comap-server.toml
export COMAP_DATABASE_URL=postgres://127.0.0.1/comap-codes
VOCABULARIES="ICD10@2019 ICD10DA@20260713 ICDO3@2 ICPC2B@2025 MEDCODEID@202506 RCD2@20200401"

force_import() {  # comap, vocabularies directory, log
  for vocabulary in $VOCABULARIES; do
    echo $vocabulary | $1 vocabulary $vocabulary delete || echo "$vocabulary was not imported"
  done
  $1 import --yes --dir $2 $VOCABULARIES 2>&1 | tee $3
}

save() {  # directory
  mkdir -p $1
  for vocabulary in $VOCABULARIES; do
    curl -sf "$API/$vocabulary" > $1/$vocabulary.json
    for table in codes hierarchy concepts; do
      # sorted, because the endpoints do not order all columns
      curl -sf "$API/$vocabulary/$table?format=csv" | sort > $1/$vocabulary-$table.csv
    done
    # without import_step, so that renamed steps do not hide the same targets
    cut -d, -f1-5 $1/$vocabulary-concepts.csv | sort > $1/$vocabulary-targets.csv
  done
}

checkout() {  # tag: a worktree with the files that are not in git, and comap built
  [ -d $S/$1 ] || git -C $R worktree add --detach $S/$1 $1
  ln -sfn $R/data $S/$1/data
  for vocabulary in ICD10@2019 ICD10DA@20260713; do
    ln -sfn $R/vocabularies/non-umls/$vocabulary/resources $S/$1/vocabularies/non-umls/$vocabulary/resources
  done
  # in the target/ of the repository, which has the dependencies
  (cd $S/$1 && SQLX_OFFLINE=true CARGO_TARGET_DIR=$R/target cargo build --bin comap --bin comap-server)
  mkdir -p $S/$1/bin
  cp $R/target/debug/comap $R/target/debug/comap-server $S/$1/bin/
}

check_database() {  # import refuses other non-UMLS vocabularies, but only after the deletes
  other=$(curl -sf $API | jq -r '.[] | select(.origin | startswith("non-umls")) | "\(.vocabulary)@\(.version)"' \
    | grep -vxF "$(tr ' ' '\n' <<< "$VOCABULARIES")" || true)
  if [ -n "$other" ]; then
    echo "non-UMLS vocabularies in comap-codes that are not in VOCABULARIES:" $other >&2
    exit 1
  fi
}

case $SIDES in
  "old new") ;;
  new) [ -d $S/cmp/old ] || { echo "no saved tables of OLD in $S/cmp/old" >&2; exit 1; } ;;
  *) echo "usage: $0 [new]" >&2; exit 1 ;;
esac

for side in $SIDES; do
  if [ $side = old ]; then checkout $OLD; else checkout $NEW; fi
done

$S/$NEW/bin/comap-server $R/comap-server.toml > $S/cmp/server.log 2>&1 &
trap "kill $!" EXIT
until curl -sf $API > /dev/null; do sleep 1; done
check_database

for side in $SIDES; do
  if [ $side = old ]; then tag=$OLD; else tag=$NEW; fi
  force_import $S/$tag/bin/comap $S/$tag/vocabularies $S/cmp/$side.log
  save $S/cmp/$side
done

diff -r $S/cmp/old $S/cmp/new > $S/cmp/diff || true
diff <(grep -i warn $S/cmp/old.log | sort) <(grep -i warn $S/cmp/new.log | sort) > $S/cmp/warnings.diff || true
for file in $S/cmp/old/*.csv $S/cmp/old/*.json; do
  name=$(basename $file)
  echo "$name: $(wc -l < $file) old, $(wc -l < $S/cmp/new/$name) new," \
    "$(diff $file $S/cmp/new/$name | grep -c '^<') removed, $(diff $file $S/cmp/new/$name | grep -c '^>') added"
done
