{% macro upload_column_lineage() %}
    {% set links = gannet_cli.column_lineage_rows() %}
    {% if links %}
        {% set relation = gannet.get_gannet_relation("dbt_column_lineage") %}
        {# dbt v2 gives a relation for a table that is not there, so whether it is there is asked too. #}
        {% if not (relation and gannet.relation_exists(relation)) %}
            {% do exceptions.raise_compiler_error(
                "There is no dbt_column_lineage table yet. Update the Gannet package, then run `dbt run --select gannet` in your project."
            ) %}
        {% endif %}
        {% do gannet.run_query("delete from " ~ relation ~ " where 1 = 1") %}
        {% do gannet.insert_rows(relation, links, should_commit=True) %}
    {% endif %}
    {# A package from before this table has no place for the columns; the links are uploaded all the same. #}
    {% set columns = gannet_cli.node_column_rows() %}
    {% if columns %}
        {% set relation = gannet.get_gannet_relation("dbt_node_columns") %}
        {% if relation and gannet.relation_exists(relation) %}
            {% do gannet.run_query("delete from " ~ relation ~ " where 1 = 1") %}
            {% do gannet.insert_rows(relation, columns, should_commit=True) %}
        {% else %}
            {% do gannet_cli.log_rows("no_node_columns_table", true) %}
        {% endif %}
    {% endif %}
{% endmacro %}
